import {
  acceleratorFromEvent,
  formatAccelerator,
  type AppStatus,
  type CleanupMode,
  type InputDevice,
  type Settings,
  type SottoClient,
} from "@sotto/client";
import { useEffect, useRef, useState } from "react";
import { isMac } from "../format";

interface Props {
  client: SottoClient;
  status: AppStatus | null;
  onClose: () => void;
  onSaved: (status: AppStatus) => void;
  onToast: (level: "success" | "error", message: string) => void;
}

const MODES: Array<{ mode: CleanupMode; title: string; body: string }> = [
  { mode: "verbatim", title: "Verbatim", body: "Only punctuation, capitalization and spacing. Every word stays." },
  { mode: "clean", title: "Clean (recommended)", body: "Also removes filler sounds (um, uh) and stutters. Tone and wording are kept." },
  { mode: "polished", title: "Polished", body: "Also fixes grammar. Uses the same safeguards; grammar fixes arrive with the local language model." },
];

const LANGUAGES: Array<[string, string]> = [
  ["", "Detect automatically"],
  ["en", "English"],
  ["es", "Spanish"],
  ["fr", "French"],
  ["de", "German"],
  ["it", "Italian"],
  ["pt", "Portuguese"],
  ["nl", "Dutch"],
  ["pl", "Polish"],
  ["ja", "Japanese"],
  ["zh", "Chinese"],
  ["hi", "Hindi"],
];

export function SettingsDialog({ client, status, onClose, onSaved, onToast }: Props) {
  const [settings, setSettings] = useState<Settings | null>(null);
  const [devices, setDevices] = useState<InputDevice[]>([]);
  const [saving, setSaving] = useState(false);
  const dialogRef = useRef<HTMLDivElement>(null);
  const mac = isMac(status?.platform);

  useEffect(() => {
    client.getSettings().then(setSettings).catch((e) => onToast("error", String(e)));
    client.listInputDevices().then(setDevices).catch(() => setDevices([]));
  }, [client, onToast]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && !(e.target as HTMLElement).closest(".keycap-input") && onClose();
    window.addEventListener("keydown", onKey);
    dialogRef.current?.focus();
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  if (!settings) return null;
  const set = <K extends keyof Settings>(k: K, v: Settings[K]) => setSettings({ ...settings, [k]: v });

  const save = async () => {
    setSaving(true);
    try {
      const next = await client.updateSettings(settings);
      onSaved(next);
      if (next.hotkeyError) onToast("error", next.hotkeyError);
      else {
        onToast("success", "Settings saved.");
        onClose();
      }
    } catch (e) {
      onToast("error", String(e));
    } finally {
      setSaving(false);
    }
  };

  const model = status?.model;

  return (
    <div className="overlay" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="settings" role="dialog" aria-modal="true" aria-labelledby="settings-title" ref={dialogRef} tabIndex={-1}>
        <h2 id="settings-title">Settings</h2>
        <p className="hint">Everything runs on this device. Nothing you say leaves it.</p>

        <fieldset>
          <legend>Dictation</legend>
          <div className="field">
            <span className="label">Shortcut</span>
            <div>
              <HotkeyInput value={settings.hotkey} mac={mac} onChange={(v) => set("hotkey", v)} />
              {status?.hotkeyError && <div className="hint bad">{status.hotkeyError}</div>}
            </div>
          </div>
          <div className="field">
            <span className="label">Activation</span>
            <select
              aria-label="Activation"
              value={settings.activationMode}
              onChange={(e) => set("activationMode", e.target.value as Settings["activationMode"])}
            >
              <option value="smart">Smart - tap to toggle, hold to talk</option>
              <option value="toggle">Toggle - press to start, press to stop</option>
              <option value="push_to_talk">Push-to-talk - hold while speaking</option>
            </select>
          </div>
          <div className="field">
            <label htmlFor="mic">Microphone</label>
            <select id="mic" value={settings.inputDevice ?? ""} onChange={(e) => set("inputDevice", e.target.value || null)}>
              <option value="">System default</option>
              {devices.map((d) => (
                <option key={d.name} value={d.name}>
                  {d.name}
                  {d.isDefault ? " (default)" : ""}
                </option>
              ))}
            </select>
          </div>
          <div className="field">
            <label htmlFor="maxlen">Maximum length</label>
            <div className="toggle">
              <input
                id="maxlen"
                type="number"
                min={1}
                max={120}
                style={{ width: 90 }}
                value={Math.round(settings.maxDurationSecs / 60)}
                onChange={(e) => set("maxDurationSecs", Math.max(1, Number(e.target.value) || 1) * 60)}
              />
              <span className="hint">minutes, then it stops and saves automatically</span>
            </div>
          </div>
        </fieldset>

        <fieldset>
          <legend>Cleanup</legend>
          <div className="radio-cards" role="radiogroup" aria-label="Cleanup mode">
            {MODES.map((m) => (
              <label key={m.mode} className="radio-card">
                <input
                  type="radio"
                  name="mode"
                  checked={settings.cleanupMode === m.mode}
                  onChange={() => set("cleanupMode", m.mode)}
                />
                <span>
                  <strong>{m.title}</strong>
                  <small>{m.body}</small>
                </span>
              </label>
            ))}
          </div>
          <p className="hint">
            The original transcription is always saved separately and never changed, so you can copy or restore it at any time.
          </p>
          <div className="field">
            <label htmlFor="vocab">Names &amp; jargon</label>
            <textarea
              id="vocab"
              placeholder="One per line, e.g. Kowalczyk, Kubernetes, Sottoboard"
              value={settings.vocabulary.join("\n")}
              onChange={(e) => set("vocabulary", e.target.value.split(/\n|,/).map((v) => v.trim()).filter(Boolean))}
            />
          </div>
        </fieldset>

        <fieldset>
          <legend>Clipboard &amp; indicator</legend>
          <label className="toggle">
            <input type="checkbox" checked={settings.autoCopy} onChange={(e) => set("autoCopy", e.target.checked)} />
            Copy the polished text to the clipboard automatically
          </label>
          <label className="toggle">
            <input type="checkbox" checked={settings.showHud} onChange={(e) => set("showHud", e.target.checked)} />
            Show the floating recording indicator
          </label>
        </fieldset>

        <fieldset>
          <legend>Speech model</legend>
          <div className="field">
            <span className="label">Status</span>
            <span>
              {model?.state === "ready" && <span className="chip success">Ready - {model.name}</span>}
              {model?.state === "loading" && <span className="chip warn">Loading {model.name}…</span>}
              {model?.state === "missing" && <span className="chip bad">No model installed</span>}
              {model?.state === "error" && <span className="chip bad">{model.error}</span>}
            </span>
          </div>
          {model?.state !== "ready" && (
            <div className="callout">
              <span>
                Download a model (one time, about 140 MB), then press Reload:
                <br />
                <code>pnpm model:download base.en</code>
                <br />
                <span className="hint">Saved to {model?.modelsDir}</span>
              </span>
            </div>
          )}
          <div className="field">
            <label htmlFor="lang">Language</label>
            <select id="lang" value={settings.language ?? ""} onChange={(e) => set("language", e.target.value || null)}>
              {LANGUAGES.map(([code, name]) => (
                <option key={code} value={code}>
                  {name}
                </option>
              ))}
            </select>
          </div>
          <div className="field">
            <label htmlFor="modelpath">Model file</label>
            <input
              id="modelpath"
              type="text"
              placeholder="Automatic (best model in the models folder)"
              value={settings.modelPath ?? ""}
              onChange={(e) => set("modelPath", e.target.value || null)}
            />
          </div>
          <div>
            <button className="btn" onClick={() => client.reloadModel()}>
              Reload model
            </button>
          </div>
        </fieldset>

        <fieldset style={{ borderBottom: 0 }}>
          <legend>Data</legend>
          <div className="field">
            <span className="label">Stored in</span>
            <code style={{ wordBreak: "break-all" }}>{status?.dataDir}</code>
          </div>
          <p className="hint">
            Every recording is written to a crash-safe journal while you speak, then saved with both the original and polished
            text. If Sotto closes unexpectedly, the recording is recovered on the next launch.
          </p>
        </fieldset>

        <div className="settings-actions">
          <button className="btn" onClick={onClose}>
            Cancel
          </button>
          <button className="btn primary" onClick={save} disabled={saving}>
            {saving ? "Saving…" : "Save"}
          </button>
        </div>
      </div>
    </div>
  );
}

function HotkeyInput({ value, mac, onChange }: { value: string; mac: boolean; onChange: (v: string) => void }) {
  const [capturing, setCapturing] = useState(false);
  const [hint, setHint] = useState<string | null>(null);
  return (
    <>
      <button
        type="button"
        className={`keycap-input${capturing ? " capturing" : ""}`}
        aria-label="Dictation shortcut"
        onClick={() => {
          setCapturing(true);
          setHint("Press the new shortcut… (Esc to cancel)");
        }}
        onBlur={() => {
          setCapturing(false);
          setHint(null);
        }}
        onKeyDown={(e) => {
          if (!capturing) return;
          e.preventDefault();
          if (e.code === "Escape") {
            setCapturing(false);
            setHint(null);
            return;
          }
          const r = acceleratorFromEvent(e, mac);
          if (r.kind === "ok") {
            onChange(r.accelerator);
            setCapturing(false);
            setHint(null);
          } else if (r.kind === "error") setHint(r.message);
        }}
      >
        {capturing ? "Press keys…" : formatAccelerator(value, mac)}
      </button>
      {hint && <div className="hint">{hint}</div>}
    </>
  );
}
