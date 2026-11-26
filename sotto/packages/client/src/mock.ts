import type { SottoClient } from "./client";
import type {
  AppStatus,
  CopyVariant,
  CoreEvent,
  DictationDetail,
  DictationEvent,
  DictationFlag,
  DictationStatus,
  DictationSummary,
  InputDevice,
  ListQuery,
  Revision,
  Settings,
  ValidationReport,
} from "./generated/index";

/**
 * In-memory stand-in for the Rust core: lets the web UI run in a plain
 * browser (`pnpm dev:web`) and powers the UI tests. It simulates recording,
 * the processing stages and delivery with realistic timing.
 */

interface Record {
  summary: DictationSummary;
  revisions: Revision[];
  events: DictationEvent[];
  rawId: string | null;
  currentId: string | null;
}

const SAMPLES: Array<[string, string]> = [
  [
    "um so i think we should move the launch to thursday because uh the docs aren't ready yet",
    "So I think we should move the launch to thursday because the docs aren't ready yet.",
  ],
  [
    "remind me to email priya about the q3 budget and the the hiring plan",
    "Remind me to email priya about the q3 budget and the hiring plan.",
  ],
  [
    "honestly that demo was freaking great, let's ship it",
    "Honestly that demo was freaking great, let's ship it.",
  ],
];

const DEFAULT_SETTINGS: Settings = {
  hotkey: "Control+Shift+Space",
  activationMode: "smart",
  cleanupMode: "clean",
  autoCopy: true,
  showHud: true,
  modelPath: null,
  language: null,
  inputDevice: null,
  maxDurationSecs: 900,
  vocabulary: [],
};

let seq = 0;
const uid = () => `mock-${Date.now().toString(36)}-${(seq++).toString(36)}`;

function report(raw: string, clean: string): ValidationReport {
  const rawWords = raw.split(/\s+/).filter(Boolean).length;
  const cleanedWords = clean.split(/\s+/).filter(Boolean).length;
  const removed = rawWords - cleanedWords;
  return {
    passed: true,
    mode: "clean",
    rawWords,
    cleanedWords,
    removedFillers: removed,
    disallowedOps: 0,
    disallowedRatio: 0,
    insertedContentWords: [],
    missingProtected: [],
    lengthRatio: cleanedWords / Math.max(1, rawWords - removed),
    decision: "accepted",
  };
}

function preview(text: string): string {
  const t = text.trim();
  return t.length > 280 ? `${t.slice(0, 280)}…` : t;
}

function silentWav(seconds: number): ArrayBuffer {
  const rate = 16000;
  const n = Math.floor(rate * seconds);
  const buf = new ArrayBuffer(44 + n * 2);
  const v = new DataView(buf);
  const str = (o: number, s: string) => [...s].forEach((c, i) => v.setUint8(o + i, c.charCodeAt(0)));
  str(0, "RIFF");
  v.setUint32(4, 36 + n * 2, true);
  str(8, "WAVEfmt ");
  v.setUint32(16, 16, true);
  v.setUint16(20, 1, true);
  v.setUint16(22, 1, true);
  v.setUint32(24, rate, true);
  v.setUint32(28, rate * 2, true);
  v.setUint16(32, 2, true);
  v.setUint16(34, 16, true);
  str(36, "data");
  v.setUint32(40, n * 2, true);
  for (let i = 0; i < n; i++) {
    const s = Math.sin((i / rate) * 2 * Math.PI * 220) * 0.15 * Math.min(1, i / 800, (n - i) / 800);
    v.setInt16(44 + i * 2, s * 32767, true);
  }
  return buf;
}

export interface MockOptions {
  /** Delay between processing stages, ms. */
  stageDelay?: number;
  /** Seed demo history. */
  seed?: boolean;
}

export class MockClient implements SottoClient {
  readonly kind = "mock" as const;
  readonly clipboard: string[] = [];
  private records = new Map<string, Record>();
  private listeners = new Set<(e: CoreEvent) => void>();
  private settings: Settings = { ...DEFAULT_SETTINGS };
  private recording: { id: string; startedAt: number; timer: ReturnType<typeof setInterval> } | null = null;
  private stageDelay: number;
  private sample = 0;

  constructor(opts: MockOptions = {}) {
    this.stageDelay = opts.stageDelay ?? 350;
    if (opts.seed ?? true) this.seedHistory();
  }

  private emit(e: CoreEvent) {
    for (const l of this.listeners) l(e);
  }

  private status(id: string, status: DictationStatus) {
    const r = this.records.get(id);
    if (!r) return;
    r.summary.status = status;
    this.emit({ type: "dictationUpdated", id, status });
  }

  private event(r: Record, kind: string, detail: string | null = null) {
    r.events.push({ at: Date.now(), kind, detail });
  }

  private addRevision(r: Record, kind: Revision["kind"], text: string, extra: Partial<Revision> = {}) {
    const rev: Revision = {
      id: uid(),
      kind,
      parentId: r.currentId,
      text,
      engine: kind === "raw" ? "whisper.cpp" : kind === "polished" ? "sotto-rules" : "user",
      modelId: kind === "raw" ? "base.en" : null,
      promptVersion: kind === "polished" ? "rules-v1" : null,
      validator: null,
      createdAt: Date.now(),
      ...extra,
    };
    r.revisions.push(rev);
    if (kind === "raw") r.rawId = rev.id;
    r.currentId = rev.id;
    r.summary.preview = preview(text);
    return rev;
  }

  private create(startedAt: number, durationMs: number, flags: DictationFlag[] = []): Record {
    const id = uid();
    const r: Record = {
      summary: {
        id,
        status: "queued",
        mode: this.settings.cleanupMode,
        startedAt,
        endedAt: startedAt + durationMs,
        durationMs,
        language: "en",
        preview: "",
        flags,
        starred: false,
        copiedAt: null,
        lastError: null,
        deletedAt: null,
      },
      revisions: [],
      events: [{ at: startedAt, kind: "recording_started", detail: null }],
      rawId: null,
      currentId: null,
    };
    this.records.set(id, r);
    return r;
  }

  private seedHistory() {
    const now = Date.now();
    const hour = 3_600_000;
    const pairs: Array<[number, number, [string, string], DictationFlag[], DictationStatus]> = [
      [now - 0.2 * hour, 6_400, SAMPLES[0]!, [], "delivered"],
      [now - 3 * hour, 4_100, SAMPLES[1]!, [], "delivered"],
      [now - 26 * hour, 3_200, SAMPLES[2]!, ["recovered"], "ready"],
    ];
    for (const [at, dur, [raw, clean], flags, status] of pairs) {
      const r = this.create(at, dur, flags);
      this.event(r, "recording_saved", `${dur} ms${flags.includes("recovered") ? ", recovered after crash" : ""}`);
      this.addRevision(r, "raw", raw);
      this.event(r, "transcribed", "base.en");
      this.addRevision(r, "polished", clean, { validator: report(raw, clean) });
      this.event(r, "polished", "accepted");
      r.summary.status = status;
      if (status === "delivered") {
        r.summary.copiedAt = at + dur + 1500;
        this.event(r, "copied", "automatic");
      }
    }
    const failed = this.create(now - 50 * hour, 2_500);
    failed.summary.status = "failed";
    failed.summary.lastError = "transcription failed: the speech engine crashed";
    this.event(failed, "failed", failed.summary.lastError);
    const starred = [...this.records.values()][1];
    if (starred) starred.summary.starred = true;
  }

  private get(id: string): Record {
    const r = this.records.get(id);
    if (!r) throw new Error(`dictation ${id} not found`);
    return r;
  }

  private detailOf(r: Record): DictationDetail {
    const find = (id: string | null) => r.revisions.find((x) => x.id === id)?.text ?? null;
    return structuredClone({
      dictation: r.summary,
      rawText: find(r.rawId),
      currentText: find(r.currentId),
      currentRevisionId: r.currentId,
      revisions: r.revisions,
      audio:
        r.summary.durationMs != null
          ? { codec: "wav/pcm_s16le", sampleRate: 16000, channels: 1, durationMs: r.summary.durationMs, bytes: 44 + r.summary.durationMs * 32 }
          : null,
      events: r.events,
    });
  }

  async appStatus(): Promise<AppStatus> {
    return {
      version: "0.1.0-mock",
      platform: typeof navigator !== "undefined" && /Mac/.test(navigator.platform) ? "macos" : "linux",
      dataDir: "(in-browser demo - nothing is saved)",
      recorder: this.recording
        ? { phase: "recording", dictationId: this.recording.id, startedAt: this.recording.startedAt }
        : { phase: "idle", dictationId: null, startedAt: null },
      model: { state: "ready", path: null, name: "ggml-base.en.bin (demo)", error: null, modelsDir: "models/" },
      hotkey: this.settings.hotkey,
      hotkeyError: null,
      pending: [...this.records.values()].filter((r) => ["queued", "transcribing", "transcribed", "polishing"].includes(r.summary.status)).length,
    };
  }

  async startDictation() {
    if (this.recording) return;
    const startedAt = Date.now();
    const r = this.create(startedAt, 0);
    r.summary.status = "recording";
    r.summary.durationMs = null;
    r.summary.endedAt = null;
    const timer = setInterval(() => {
      const captured = Date.now() - startedAt;
      this.emit({ type: "level", rms: 0.05 + Math.random() * 0.25, capturedMs: captured });
    }, 250);
    this.recording = { id: r.summary.id, startedAt, timer };
    this.emit({ type: "recorder", phase: "recording", dictationId: r.summary.id, startedAt });
    this.emit({ type: "dictationUpdated", id: r.summary.id, status: "recording" });
  }

  async stopDictation() {
    const rec = this.recording;
    if (!rec) return;
    clearInterval(rec.timer);
    this.recording = null;
    this.emit({ type: "recorder", phase: "idle", dictationId: null, startedAt: null });
    const r = this.get(rec.id);
    const duration = Math.max(800, Date.now() - rec.startedAt);
    r.summary.durationMs = duration;
    r.summary.endedAt = rec.startedAt + duration;
    this.event(r, "recording_saved", `${duration} ms`);
    this.status(rec.id, "queued");
    const [raw, clean] = SAMPLES[this.sample++ % SAMPLES.length]!;
    const step = (fn: () => void, n: number) => setTimeout(fn, this.stageDelay * n);
    step(() => this.status(rec.id, "transcribing"), 1);
    step(() => {
      this.addRevision(r, "raw", raw);
      this.event(r, "transcribed", "base.en");
      this.status(rec.id, "transcribed");
    }, 2);
    step(() => this.status(rec.id, "polishing"), 3);
    step(() => {
      this.addRevision(r, "polished", clean, { validator: report(raw, clean) });
      this.event(r, "polished", "accepted");
      this.status(rec.id, "ready");
      if (this.settings.autoCopy) {
        void this.writeClipboard(clean);
        r.summary.copiedAt = Date.now();
        this.event(r, "copied", "automatic");
        this.emit({ type: "delivered", id: rec.id, preview: clean.slice(0, 80) });
        this.status(rec.id, "delivered");
      }
    }, 4);
  }

  async toggleDictation() {
    return this.recording ? this.stopDictation() : this.startDictation();
  }

  async cancelDictation() {
    const rec = this.recording;
    if (!rec) return;
    clearInterval(rec.timer);
    this.recording = null;
    this.emit({ type: "recorder", phase: "idle", dictationId: null, startedAt: null });
    const r = this.get(rec.id);
    r.summary.durationMs = Date.now() - rec.startedAt;
    r.summary.deletedAt = Date.now();
    this.event(r, "cancelled");
    this.status(rec.id, "cancelled");
  }

  async listDictations(query: ListQuery): Promise<DictationSummary[]> {
    const terms = (query.search ?? "").toLowerCase().split(/\s+/).filter(Boolean);
    const view = query.view ?? "all";
    const rows = [...this.records.values()].filter((r) => {
      const s = r.summary;
      if (view === "trash") {
        if (s.deletedAt == null) return false;
      } else if (s.deletedAt != null) return false;
      if (view === "starred" && !s.starred) return false;
      if (view === "needs_attention" && !(s.status === "failed" || s.lastError || (s.flags.includes("recovered") && s.copiedAt == null))) return false;
      if (terms.length) {
        const body = r.revisions.map((x) => x.text).join("\n").toLowerCase();
        if (!terms.every((t) => body.includes(t))) return false;
      }
      return true;
    });
    rows.sort((a, b) => b.summary.startedAt - a.summary.startedAt);
    return structuredClone(rows.slice(0, query.limit ?? 100).map((r) => r.summary));
  }

  async getDictation(id: string) {
    return this.detailOf(this.get(id));
  }

  private async writeClipboard(text: string) {
    this.clipboard.push(text);
    try {
      await navigator.clipboard?.writeText(text);
    } catch {
      /* browsers may block clipboard writes without a user gesture */
    }
  }

  async copyDictation(id: string, variant: CopyVariant) {
    const d = this.detailOf(this.get(id));
    const text = variant === "original" ? d.rawText : d.currentText;
    if (text == null) throw new Error("This dictation has no text yet.");
    await this.writeClipboard(text);
    const r = this.get(id);
    r.summary.copiedAt = Date.now();
    this.event(r, "copied", variant);
    this.emit({ type: "dictationUpdated", id, status: r.summary.status });
  }

  async copyLast() {
    const latest = (await this.listDictations({ search: null, view: "all", limit: 50, before: null })).find((s) => s.preview);
    if (latest) await this.copyDictation(latest.id, "current");
  }

  async saveEdit(id: string, text: string) {
    const r = this.get(id);
    this.addRevision(r, "user_edit", text);
    if (!r.summary.flags.includes("edited")) r.summary.flags.push("edited");
    this.event(r, "edited");
    this.emit({ type: "dictationUpdated", id, status: r.summary.status });
    return this.detailOf(r);
  }

  async restoreRevision(id: string, revisionId: string) {
    const r = this.get(id);
    const source = r.revisions.find((x) => x.id === revisionId);
    if (!source) throw new Error("revision not found");
    this.addRevision(r, "restore", source.text, { parentId: revisionId });
    this.event(r, "restored", revisionId);
    this.emit({ type: "dictationUpdated", id, status: r.summary.status });
    return this.detailOf(r);
  }

  async retryDictation(id: string) {
    const r = this.get(id);
    r.summary.lastError = null;
    const [raw, clean] = SAMPLES[0]!;
    this.status(id, "transcribing");
    setTimeout(() => {
      if (!r.rawId) this.addRevision(r, "raw", raw);
      this.addRevision(r, "polished", clean, { validator: report(raw, clean) });
      this.status(id, "ready");
    }, this.stageDelay * 2);
  }

  async setStarred(id: string, starred: boolean) {
    const r = this.get(id);
    r.summary.starred = starred;
    this.emit({ type: "dictationUpdated", id, status: r.summary.status });
  }

  async trashDictation(id: string) {
    const r = this.get(id);
    r.summary.deletedAt = Date.now();
    this.event(r, "trashed");
    this.emit({ type: "dictationUpdated", id, status: r.summary.status });
  }

  async restoreDictation(id: string) {
    const r = this.get(id);
    r.summary.deletedAt = null;
    this.event(r, "restored_from_trash");
    this.emit({ type: "dictationUpdated", id, status: r.summary.status });
  }

  async readAudio(id: string) {
    const r = this.get(id);
    return silentWav(Math.min(10, (r.summary.durationMs ?? 1000) / 1000));
  }

  async getSettings() {
    return { ...this.settings };
  }

  async updateSettings(settings: Settings) {
    this.settings = { ...settings };
    return this.appStatus();
  }

  async listInputDevices(): Promise<InputDevice[]> {
    return [
      { name: "MacBook Pro Microphone", isDefault: true },
      { name: "USB Podcast Mic", isDefault: false },
    ];
  }

  async reloadModel() {
    this.emit({ type: "model", state: "ready", path: null, name: "ggml-base.en.bin (demo)", error: null, modelsDir: "models/" });
  }

  onEvent(handler: (e: CoreEvent) => void) {
    this.listeners.add(handler);
    return () => {
      this.listeners.delete(handler);
    };
  }
}
