//! Microphone capture through cpal.
//!
//! `cpal::Stream` is not `Send` on every platform, so the stream is created,
//! played and dropped on its own thread. The microphone is open only between
//! `start` and `stop` (no pre-roll, no always-on listening).

use std::sync::mpsc;
use std::thread::JoinHandle;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};

use crate::recorder::{AudioChunk, AudioSource, ChunkSink, RunningSource};
use crate::AudioError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputDeviceInfo {
    pub name: String,
    pub is_default: bool,
}

fn device_name(device: &cpal::Device) -> String {
    device
        .description()
        .map(|d| d.name().to_string())
        .unwrap_or_else(|_| "Unknown device".to_string())
}

pub fn list_input_devices() -> Vec<InputDeviceInfo> {
    let host = cpal::default_host();
    let default_name = host.default_input_device().map(|d| device_name(&d));
    let Ok(devices) = host.input_devices() else { return Vec::new() };
    let mut out: Vec<InputDeviceInfo> = devices
        .map(|d| {
            let name = device_name(&d);
            InputDeviceInfo { is_default: Some(&name) == default_name.as_ref(), name }
        })
        .collect();
    out.dedup_by(|a, b| a.name == b.name);
    out
}

/// The system microphone (or a named input device, falling back to the default).
pub struct MicSource {
    device_name: Option<String>,
}

impl MicSource {
    pub fn new(device_name: Option<String>) -> Self {
        Self { device_name }
    }
}

struct RunningMic {
    stop_tx: mpsc::Sender<()>,
    handle: Option<JoinHandle<()>>,
}

impl RunningSource for RunningMic {
    fn stop(mut self: Box<Self>) {
        let _ = self.stop_tx.send(());
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl AudioSource for MicSource {
    fn start(self: Box<Self>, sink: ChunkSink) -> Result<Box<dyn RunningSource>, AudioError> {
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), AudioError>>();
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let wanted = self.device_name.clone();
        let handle = std::thread::Builder::new().name("sotto-mic".into()).spawn(move || {
            let stream = match open_stream(wanted, sink) {
                Ok(s) => s,
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                    return;
                }
            };
            if let Err(e) = stream.play() {
                let _ = ready_tx.send(Err(AudioError::Device(e.to_string())));
                return;
            }
            let _ = ready_tx.send(Ok(()));
            let _ = stop_rx.recv();
            drop(stream); // closes the microphone
        })?;
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Box::new(RunningMic { stop_tx, handle: Some(handle) })),
            Ok(Err(e)) => {
                let _ = handle.join();
                Err(e)
            }
            Err(_) => Err(AudioError::ThreadPanicked),
        }
    }
}

fn open_stream(wanted: Option<String>, sink: ChunkSink) -> Result<cpal::Stream, AudioError> {
    let host = cpal::default_host();
    let device = wanted
        .as_ref()
        .and_then(|name| {
            host.input_devices()
                .ok()?
                .find(|d| &device_name(d) == name)
        })
        .or_else(|| host.default_input_device())
        .ok_or_else(|| AudioError::Device("No microphone found. Connect one or check your system's input settings.".into()))?;
    let supported = device
        .default_input_config()
        .map_err(|e| AudioError::Device(format!("Microphone unavailable: {e}")))?;
    let format = supported.sample_format();
    let config = supported.config();
    tracing::info!(
        device = %device_name(&device),
        rate = config.sample_rate,
        channels = config.channels,
        ?format,
        "opening microphone"
    );
    match format {
        SampleFormat::F32 => build::<f32>(&device, config, sink),
        SampleFormat::I16 => build::<i16>(&device, config, sink),
        SampleFormat::U16 => build::<u16>(&device, config, sink),
        SampleFormat::I32 => build::<i32>(&device, config, sink),
        SampleFormat::I8 => build::<i8>(&device, config, sink),
        SampleFormat::U8 => build::<u8>(&device, config, sink),
        SampleFormat::F64 => build::<f64>(&device, config, sink),
        other => Err(AudioError::Device(format!("unsupported sample format {other:?}"))),
    }
}

fn build<T>(device: &cpal::Device, config: cpal::StreamConfig, sink: ChunkSink) -> Result<cpal::Stream, AudioError>
where
    T: SizedSample + Send + 'static,
    f32: FromSample<T>,
{
    let sample_rate = config.sample_rate;
    let channels = config.channels;
    let err_sink = sink.clone();
    device
        .build_input_stream::<T, _, _>(
            config,
            move |data: &[T], _info| {
                let samples: Vec<f32> = data.iter().map(|s| s.to_sample::<f32>()).collect();
                sink.push(AudioChunk { samples, sample_rate, channels });
            },
            move |err| err_sink.error(format!("Microphone error: {err}")),
            None,
        )
        .map_err(|e| AudioError::Device(format!("Could not open microphone: {e}")))
}
