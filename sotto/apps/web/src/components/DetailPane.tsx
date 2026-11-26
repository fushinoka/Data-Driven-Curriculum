import type { DictationDetail, NoticeLevel, Revision, SottoClient } from "@sotto/client";
import { useEffect, useState } from "react";
import { FLAG_LABEL, formatClock, formatDuration, isProcessing, longDate, STATUS_LABEL } from "../format";
import { DiffView } from "./DiffView";
import { IconBack, IconCopy, IconLock, IconRetry, IconStar, IconTrash } from "./icons";

type Tab = "current" | "original" | "changes";

interface Props {
  client: SottoClient;
  id: string;
  revision: number;
  onToast: (level: NoticeLevel, message: string) => void;
  onBack: () => void;
}

const KIND_LABEL: Record<Revision["kind"], string> = {
  raw: "Original transcription",
  polished: "Polished",
  user_edit: "Your edit",
  restore: "Restored",
};

export function DetailPane({ client, id, revision, onToast, onBack }: Props) {
  const [detail, setDetail] = useState<DictationDetail | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [tab, setTab] = useState<Tab>("current");
  const [editing, setEditing] = useState<string | null>(null);
  const [audioUrl, setAudioUrl] = useState<string | null>(null);

  useEffect(() => {
    setTab("current");
    setEditing(null);
  }, [id]);

  useEffect(() => {
    let cancelled = false;
    client
      .getDictation(id)
      .then((d) => {
        if (!cancelled) {
          setDetail(d);
          setError(null);
        }
      })
      .catch((e) => !cancelled && setError(String(e)));
    return () => {
      cancelled = true;
    };
  }, [client, id, revision]);

  const hasAudio = detail?.audio != null;
  useEffect(() => {
    if (!hasAudio) return;
    let url: string | null = null;
    let cancelled = false;
    client
      .readAudio(id)
      .then((buf) => {
        if (cancelled) return;
        url = URL.createObjectURL(new Blob([buf], { type: "audio/wav" }));
        setAudioUrl(url);
      })
      .catch(() => setAudioUrl(null));
    return () => {
      cancelled = true;
      if (url) URL.revokeObjectURL(url);
      setAudioUrl(null);
    };
  }, [client, id, hasAudio]);

  if (error) return <div className="detail"><div className="callout bad">{error}</div></div>;
  if (!detail) return <div className="detail" aria-busy="true" />;

  const d = detail.dictation;
  const current = detail.currentText ?? "";
  const raw = detail.rawText ?? "";
  const hasText = detail.currentText != null;
  const run = (p: Promise<unknown>, ok?: string) =>
    p.then(() => ok && onToast("success", ok)).catch((e) => onToast("error", String(e)));

  const copy = (variant: "current" | "original") =>
    run(client.copyDictation(id, variant), variant === "original" ? "Original wording copied." : "Copied to clipboard.");

  const saveEdit = async () => {
    if (editing == null) return;
    try {
      setDetail(await client.saveEdit(id, editing));
      setEditing(null);
      onToast("success", "Edit saved. The original is unchanged.");
    } catch (e) {
      onToast("error", String(e));
    }
  };

  const restore = async (revisionId: string) => {
    try {
      setDetail(await client.restoreRevision(id, revisionId));
      onToast("success", "Version restored.");
    } catch (e) {
      onToast("error", String(e));
    }
  };

  return (
    <article className="detail" aria-label="Dictation">
      <button className="btn ghost mobile-back" onClick={onBack} style={{ alignSelf: "flex-start" }} aria-label="Back to history">
        <IconBack /> History
      </button>
      <header className="detail-header">
        <div>
          <h1 className="detail-title">{longDate(d.startedAt)}</h1>
          <div className="detail-sub">
            <span>{formatDuration(d.durationMs)}</span>
            {d.language && <span>· {d.language.toUpperCase()}</span>}
            <span>· {d.mode} cleanup</span>
            <span className={`chip ${d.status === "failed" ? "bad" : isProcessing(d.status) ? "warn" : d.status === "delivered" ? "success" : ""}`}>
              {STATUS_LABEL[d.status]}
            </span>
            {d.flags.map((f) => (
              <span key={f} className="chip">
                {FLAG_LABEL[f]}
              </span>
            ))}
          </div>
        </div>
        <button
          className={`icon-btn${d.starred ? " on" : ""}`}
          aria-pressed={d.starred}
          aria-label={d.starred ? "Unstar" : "Star"}
          onClick={() => run(client.setStarred(id, !d.starred))}
        >
          <IconStar size={18} filled={d.starred} />
        </button>
      </header>

      <Callouts detail={detail} onRetry={() => run(client.retryDictation(id), "Retrying…")} onRestore={() => run(client.restoreDictation(id), "Restored from Trash.")} />

      {hasText && (
        <>
          <div className="segmented" role="tablist" aria-label="Text version">
            {(
              [
                ["current", "Polished"],
                ["original", "Original"],
                ["changes", "Changes"],
              ] as const
            ).map(([t, label]) => (
              <button key={t} role="tab" aria-selected={tab === t} onClick={() => setTab(t)}>
                {label}
              </button>
            ))}
          </div>

          <div className="text-card" role="tabpanel">
            {tab === "current" &&
              (editing != null ? (
                <textarea
                  aria-label="Edit text"
                  value={editing}
                  autoFocus
                  onChange={(e) => setEditing(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) void saveEdit();
                    if (e.key === "Escape") setEditing(null);
                  }}
                />
              ) : (
                <p className="text-body">{current || <em className="hint">Empty</em>}</p>
              ))}
            {tab === "original" && (
              <>
                <p className="text-body mono">{raw || <em className="hint">No speech was detected.</em>}</p>
                <div className="text-note">
                  <IconLock size={13} /> Exactly what the speech engine heard. This version is never modified.
                </div>
              </>
            )}
            {tab === "changes" && <DiffView before={raw} after={current} />}
          </div>

          <div className="actions">
            {editing != null ? (
              <>
                <button className="btn primary" onClick={saveEdit}>
                  Save edit
                </button>
                <button className="btn" onClick={() => setEditing(null)}>
                  Cancel
                </button>
                <span className="hint">⌘/Ctrl + Enter to save</span>
              </>
            ) : (
              <>
                <button className="btn primary" onClick={() => copy("current")} disabled={!current}>
                  <IconCopy /> Copy
                </button>
                <button className="btn" onClick={() => copy("original")} disabled={!raw}>
                  <IconCopy /> Copy original
                </button>
                <button className="btn" onClick={() => { setTab("current"); setEditing(current); }}>
                  Edit
                </button>
                <span className="spacer" />
                {d.deletedAt == null ? (
                  <button className="btn ghost danger" onClick={() => run(client.trashDictation(id), "Moved to Trash.")}>
                    <IconTrash /> Trash
                  </button>
                ) : (
                  <button className="btn" onClick={() => run(client.restoreDictation(id), "Restored from Trash.")}>
                    Restore
                  </button>
                )}
              </>
            )}
          </div>
        </>
      )}

      {!hasText && d.deletedAt == null && d.status !== "failed" && !isProcessing(d.status) && d.status !== "recording" && (
        <div className="actions">
          <button className="btn ghost danger" onClick={() => run(client.trashDictation(id), "Moved to Trash.")}>
            <IconTrash /> Trash
          </button>
        </div>
      )}

      {detail.audio && (
        <section>
          <h2 className="section-title">Recording</h2>
          <div className="audio">
            {audioUrl ? <audio controls src={audioUrl} preload="metadata" /> : <span className="hint">Loading audio…</span>}
            <span className="hint">
              {formatDuration(detail.audio.durationMs)} · {(detail.audio.bytes / 1024 / 1024).toFixed(1)} MB
            </span>
          </div>
        </section>
      )}

      {detail.revisions.length > 0 && (
        <section>
          <h2 className="section-title">Versions</h2>
          <ul className="timeline">
            {[...detail.revisions].reverse().map((r) => (
              <li key={r.id}>
                <time>{formatClock(r.createdAt)}</time>
                <span>
                  {KIND_LABEL[r.kind]}
                  <span className="muted">
                    {r.modelId ? ` · ${r.modelId}` : ""}
                    {r.validator ? ` · validator ${r.validator.passed ? "passed" : "rejected"}` : ""}
                    {r.id === detail.currentRevisionId ? " · current" : ""}
                  </span>
                </span>
                {r.id !== detail.currentRevisionId ? (
                  <button className="btn ghost" onClick={() => restore(r.id)}>
                    Use this
                  </button>
                ) : (
                  <span />
                )}
              </li>
            ))}
          </ul>
        </section>
      )}

      <details>
        <summary className="section-title" style={{ cursor: "pointer" }}>
          Activity log
        </summary>
        <ul className="timeline" style={{ marginTop: 8 }}>
          {detail.events.map((e, i) => (
            <li key={i}>
              <time>{formatClock(e.at)}</time>
              <span>{e.kind.replace(/_/g, " ")}</span>
              <span className="muted">{e.detail}</span>
            </li>
          ))}
        </ul>
      </details>
    </article>
  );
}

function Callouts({ detail, onRetry, onRestore }: { detail: DictationDetail; onRetry: () => void; onRestore: () => void }) {
  const d = detail.dictation;
  const out = [];
  if (d.deletedAt != null)
    out.push(
      <div key="trash" className="callout">
        <span style={{ flex: 1 }}>{d.status === "cancelled" ? "Cancelled recording - kept in Trash with its audio." : "In Trash."}</span>
        <button className="btn" onClick={onRestore}>Restore</button>
      </div>,
    );
  if (d.status === "recording") out.push(<div key="rec" className="callout info">Listening… the audio is being saved as you speak.</div>);
  if (isProcessing(d.status))
    out.push(
      <div key="proc" className="callout">
        {d.lastError ?? "Transcribing and polishing - this takes a moment."}
      </div>,
    );
  if (d.status === "failed")
    out.push(
      <div key="fail" className="callout bad">
        <span style={{ flex: 1 }}>
          <strong>Transcription failed.</strong> {d.lastError} {detail.audio ? "The audio is safe - you can retry." : ""}
        </span>
        {detail.audio && (
          <button className="btn" onClick={onRetry}>
            <IconRetry /> Retry
          </button>
        )}
      </div>,
    );
  if (d.flags.includes("recovered") && detail.audio)
    out.push(
      <div key="recovered" className="callout info">
        Recovered after Sotto closed unexpectedly. Nothing was copied automatically - review it and copy when you're ready.
      </div>,
    );
  if (d.flags.includes("no_speech")) out.push(<div key="nospeech" className="callout">No speech was detected. The recording is kept in case you need it.</div>);
  if (d.flags.includes("polish_fallback"))
    out.push(<div key="fallback" className="callout info">Cleanup kept closer to your original wording to avoid changing what you said.</div>);
  return <>{out}</>;
}
