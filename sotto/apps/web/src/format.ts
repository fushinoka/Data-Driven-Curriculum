import type { DictationFlag, DictationStatus } from "@sotto/client";

export function formatDuration(ms: number | null | undefined): string {
  if (ms == null) return "–";
  const total = Math.max(0, Math.round(ms / 1000));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const pad = (n: number) => n.toString().padStart(2, "0");
  return h > 0 ? `${h}:${pad(m)}:${pad(s)}` : `${m}:${pad(s)}`;
}

export function formatClock(ts: number): string {
  return new Date(ts).toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });
}

function startOfDay(ts: number): number {
  const d = new Date(ts);
  d.setHours(0, 0, 0, 0);
  return d.getTime();
}

export function dayLabel(ts: number, now = Date.now()): string {
  const diff = Math.round((startOfDay(now) - startOfDay(ts)) / 86_400_000);
  if (diff === 0) return "Today";
  if (diff === 1) return "Yesterday";
  const d = new Date(ts);
  if (diff < 7) return d.toLocaleDateString(undefined, { weekday: "long" });
  return d.toLocaleDateString(undefined, {
    month: "short",
    day: "numeric",
    year: d.getFullYear() === new Date(now).getFullYear() ? undefined : "numeric",
  });
}

export function longDate(ts: number): string {
  return new Date(ts).toLocaleString(undefined, {
    weekday: "long",
    month: "long",
    day: "numeric",
    hour: "numeric",
    minute: "2-digit",
  });
}

export const STATUS_LABEL: Record<DictationStatus, string> = {
  recording: "Recording",
  queued: "Queued",
  transcribing: "Transcribing",
  transcribed: "Transcribed",
  polishing: "Polishing",
  ready: "Ready",
  delivered: "Copied",
  cancelled: "Cancelled",
  failed: "Failed",
};

export const FLAG_LABEL: Record<DictationFlag, string> = {
  recovered: "Recovered",
  interrupted: "Interrupted",
  no_speech: "No speech",
  polish_fallback: "Kept original wording",
  edited: "Edited",
  no_audio: "No audio",
};

export function isProcessing(status: DictationStatus): boolean {
  return status === "queued" || status === "transcribing" || status === "transcribed" || status === "polishing";
}

export function isMac(platform?: string): boolean {
  if (platform) return platform === "macos";
  return typeof navigator !== "undefined" && /Mac|iPhone|iPad/.test(navigator.platform);
}
