import type { CoreEvent, DictationStatus, SottoClient } from "@sotto/client";
import { useEffect, useState } from "react";
import { formatDuration } from "../format";
import { LogoMark } from "./Logo";

type Phase =
  | { kind: "idle" }
  | { kind: "listening" }
  | { kind: "processing"; status: DictationStatus }
  | { kind: "copied"; preview: string }
  | { kind: "done"; message: string }
  | { kind: "problem"; message: string };

/** The floating indicator window (`index.html#/hud`). Never takes focus. */
export function Hud({ client }: { client: SottoClient }) {
  const [phase, setPhase] = useState<Phase>({ kind: "idle" });
  const [liveId, setLiveId] = useState<string | null>(null);
  const [ms, setMs] = useState(0);
  const [levels, setLevels] = useState<number[]>([]);
  const [modelReady, setModelReady] = useState(true);

  useEffect(() => {
    client.appStatus().then((s) => setModelReady(s.model.state === "ready")).catch(() => {});
  }, [client]);

  useEffect(
    () =>
      client.onEvent((e: CoreEvent) => {
        if (e.type === "recorder" && e.phase === "recording") {
          setLiveId(e.dictationId);
          setMs(0);
          setLevels([]);
          setPhase({ kind: "listening" });
        } else if (e.type === "level") {
          setMs(e.capturedMs);
          setLevels((l) => [...l.slice(-11), e.rms]);
        } else if (e.type === "model") {
          setModelReady(e.state === "ready");
        } else if (e.type === "delivered" && e.id === liveId) {
          setPhase({ kind: "copied", preview: e.preview });
        } else if (e.type === "dictationUpdated" && e.id === liveId) {
          setPhase((p) => next(p, e.status, modelReady));
        } else if (e.type === "notice" && e.level === "error") {
          setPhase({ kind: "problem", message: e.message });
        }
      }),
    [client, liveId, modelReady],
  );

  const bars = [...levels.slice(-7)];
  while (bars.length < 7) bars.unshift(0);

  return (
    <div className="hud" role="status" aria-live="polite">
      {phase.kind === "listening" ? (
        <span className="levels" aria-hidden="true">
          {bars.map((rms, i) => (
            <span key={i} style={{ height: `${5 + Math.min(1, rms * 5) * 22}px` }} />
          ))}
        </span>
      ) : (
        <LogoMark size={26} />
      )}
      <span className="hud-text">
        {phase.kind === "idle" && "Sotto is ready"}
        {phase.kind === "listening" && (
          <>
            <strong>Listening</strong> <span className="hud-time">{formatDuration(ms)}</span>
          </>
        )}
        {phase.kind === "processing" && <strong>{phase.status === "polishing" ? "Polishing…" : "Transcribing…"}</strong>}
        {phase.kind === "copied" && (
          <>
            <strong>Copied ✓</strong> {phase.preview}
          </>
        )}
        {phase.kind === "done" && phase.message}
        {phase.kind === "problem" && <strong>{phase.message}</strong>}
      </span>
      {phase.kind === "listening" && <span className="hud-hint">Esc to cancel</span>}
    </div>
  );
}

function next(p: Phase, status: DictationStatus, modelReady: boolean): Phase {
  switch (status) {
    case "queued":
      return modelReady ? { kind: "processing", status } : { kind: "done", message: "Saved - waiting for a speech model" };
    case "transcribing":
    case "transcribed":
    case "polishing":
      return { kind: "processing", status };
    case "ready":
      return p.kind === "copied" ? p : { kind: "done", message: "Saved to History" };
    case "cancelled":
      return { kind: "done", message: "Cancelled - kept in Trash" };
    case "failed":
      return { kind: "problem", message: "Couldn't transcribe - audio saved" };
    default:
      return p;
  }
}
