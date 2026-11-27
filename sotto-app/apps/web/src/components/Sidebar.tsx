import { formatAccelerator, type AppStatus, type ListView, type RecorderState } from "@sotto/client";
import { formatDuration, isMac } from "../format";
import { IconAlert, IconInbox, IconMic, IconSettings, IconStar, IconStop, IconTrash } from "./icons";
import { LogoMark } from "./Logo";

interface Props {
  status: AppStatus | null;
  recorder: RecorderState;
  capturedMs: number;
  levels: number[];
  view: ListView;
  attention: number;
  onView: (v: ListView) => void;
  onDictate: () => void;
  onSettings: () => void;
}

const NAV: Array<{ view: ListView; label: string; icon: typeof IconInbox }> = [
  { view: "all", label: "History", icon: IconInbox },
  { view: "starred", label: "Starred", icon: IconStar },
  { view: "needs_attention", label: "Needs attention", icon: IconAlert },
  { view: "trash", label: "Trash", icon: IconTrash },
];

export function Sidebar({ status, recorder, capturedMs, levels, view, attention, onView, onDictate, onSettings }: Props) {
  const recording = recorder.phase === "recording";
  const mac = isMac(status?.platform);
  const hotkey = status ? formatAccelerator(status.hotkey, mac) : "";
  const model = status?.model;
  const modelDot = model?.state === "ready" ? "ok" : model?.state === "loading" ? "warn" : "bad";
  const modelText =
    model?.state === "ready"
      ? (model.name ?? "Speech model ready").replace(/^ggml-|\.bin$/g, "")
      : model?.state === "loading"
        ? "Loading speech model…"
        : model?.state === "error"
          ? "Speech model failed to load"
          : "No speech model";

  return (
    <aside className="sidebar" aria-label="Sotto">
      <div className="brand">
        <LogoMark size={30} />
        <span className="wordmark">sotto</span>
      </div>

      <button
        className={`dictate${recording ? " recording" : ""}`}
        onClick={onDictate}
        aria-label={recording ? "Stop dictation" : "Start dictation"}
      >
        <span className="dictate-main">
          {recording ? <IconStop size={18} /> : <IconMic size={18} />}
          <span className="label">{recording ? `Stop · ${formatDuration(capturedMs)}` : "Dictate"}</span>
          {recording && <Levels levels={levels} light />}
        </span>
        <span className="dictate-hint">{recording ? "Esc cancels" : hotkey ? `or press ${hotkey} anywhere` : ""}</span>
      </button>

      <nav className="nav" aria-label="Views">
        {NAV.map(({ view: v, label, icon: Icon }) => (
          <button key={v} aria-current={v === view ? "page" : undefined} onClick={() => onView(v)} title={label}>
            <Icon size={17} />
            <span className="label">{label}</span>
            {v === "needs_attention" && attention > 0 && <span className="count">{attention}</span>}
          </button>
        ))}
      </nav>

      <div className="sidebar-footer">
        <div className="status-chip" title={model?.path ?? model?.modelsDir ?? ""}>
          <span className={`dot ${modelDot}`} />
          <span className="footer-detail">{modelText}</span>
        </div>
        {status && status.pending > 0 && (
          <div className="status-chip">
            <span className="dot warn" />
            <span className="footer-detail">{status.pending} waiting to process</span>
          </div>
        )}
        <div className="status-chip">
          <span className={`dot ${status?.hotkeyError ? "bad" : "ok"}`} />
          <span className="footer-detail">{status?.hotkeyError ? "Shortcut unavailable" : `Shortcut ${hotkey}`}</span>
        </div>
        <div className="nav">
          <button onClick={onSettings} title="Settings">
            <IconSettings size={17} />
            <span className="label">Settings</span>
          </button>
        </div>
      </div>
    </aside>
  );
}

export function Levels({ levels, light, bars = 5 }: { levels: number[]; light?: boolean; bars?: number }) {
  const recent = levels.slice(-bars);
  while (recent.length < bars) recent.unshift(0);
  return (
    <span className="levels" aria-hidden="true" style={{ marginLeft: "auto", height: 18 }}>
      {recent.map((rms, i) => (
        <span
          key={i}
          style={{
            height: `${4 + Math.min(1, rms * 5) * 14}px`,
            background: light ? "currentColor" : undefined,
          }}
        />
      ))}
    </span>
  );
}
