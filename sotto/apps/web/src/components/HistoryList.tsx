import type { DictationSummary, ListView } from "@sotto/client";
import { forwardRef, type KeyboardEvent } from "react";
import { dayLabel, FLAG_LABEL, formatClock, formatDuration, isProcessing, STATUS_LABEL } from "../format";
import { IconStar } from "./icons";

interface Props {
  items: DictationSummary[];
  loading: boolean;
  view: ListView;
  search: string;
  selectedId: string | null;
  onSearch: (s: string) => void;
  onSelect: (id: string) => void;
  onCopy: (id: string, original: boolean) => void;
}

const EMPTY: Record<ListView, [string, string]> = {
  all: ["Nothing dictated yet", "Press the shortcut anywhere, speak, and press it again. The text lands on your clipboard and is kept here."],
  starred: ["No starred dictations", "Star a dictation to keep it handy."],
  needs_attention: ["All clear", "Recovered, failed or waiting dictations show up here."],
  trash: ["Trash is empty", "Cancelled and deleted dictations stay here, with their audio."],
};

export const HistoryList = forwardRef<HTMLInputElement, Props>(function HistoryList(
  { items, loading, view, search, selectedId, onSearch, onSelect, onCopy },
  searchRef,
) {
  const groups: Array<{ label: string; items: DictationSummary[] }> = [];
  for (const item of items) {
    const label = dayLabel(item.startedAt);
    const last = groups[groups.length - 1];
    if (last?.label === label) last.items.push(item);
    else groups.push({ label, items: [item] });
  }

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const idx = items.findIndex((i) => i.id === selectedId);
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      const next = items[Math.max(0, Math.min(items.length - 1, idx + (e.key === "ArrowDown" ? 1 : -1)))];
      if (next) {
        onSelect(next.id);
        document.getElementById(`row-${next.id}`)?.focus();
      }
    } else if (e.key === "Enter" && selectedId) {
      e.preventDefault();
      onCopy(selectedId, e.shiftKey);
    }
  };

  return (
    <section className="list-pane" aria-label="Dictation history">
      <div className="search">
        <label className="sr-only" htmlFor="search">
          Search dictations
        </label>
        <input
          id="search"
          ref={searchRef}
          type="search"
          placeholder="Search everything you've said…  ( / )"
          value={search}
          onChange={(e) => onSearch(e.target.value)}
          autoComplete="off"
          spellCheck={false}
        />
      </div>
      <div className="list" role="listbox" aria-label="Dictations" onKeyDown={onKeyDown}>
        {items.length === 0 && !loading && (
          <div className="empty">
            <h3>{search ? "No matches" : EMPTY[view][0]}</h3>
            <p>{search ? `Nothing in ${view === "all" ? "your history" : "this view"} matches “${search}”. Search covers both the original and the polished text.` : EMPTY[view][1]}</p>
          </div>
        )}
        {groups.map((g) => (
          <div key={g.label} role="group" aria-label={g.label}>
            <div className="group-label">{g.label}</div>
            {g.items.map((item) => (
              <Row key={item.id} item={item} selected={item.id === selectedId} onSelect={onSelect} />
            ))}
          </div>
        ))}
      </div>
    </section>
  );
});

function Row({ item, selected, onSelect }: { item: DictationSummary; selected: boolean; onSelect: (id: string) => void }) {
  const placeholder = !item.preview;
  const text = item.preview || placeholderText(item);
  return (
    <button
      id={`row-${item.id}`}
      className="row"
      role="option"
      aria-selected={selected}
      onClick={() => onSelect(item.id)}
    >
      <span className={`row-text${placeholder ? " placeholder" : ""}`}>{text}</span>
      <span className="row-meta">
        <span>{formatClock(item.startedAt)}</span>
        <span aria-hidden="true">·</span>
        <span>{formatDuration(item.durationMs)}</span>
        <StatusChip item={item} />
        {item.flags
          .filter((f) => f !== "no_audio")
          .map((f) => (
            <span key={f} className={`chip ${f === "recovered" || f === "interrupted" ? "warn" : ""}`}>
              {FLAG_LABEL[f]}
            </span>
          ))}
        {item.starred && <IconStar size={13} filled style={{ color: "var(--accent)", marginLeft: "auto" }} aria-label="Starred" />}
      </span>
    </button>
  );
}

function placeholderText(item: DictationSummary): string {
  if (item.status === "recording") return "Listening…";
  if (isProcessing(item.status)) return item.lastError ? "Waiting for a speech model…" : "Transcribing…";
  if (item.status === "failed") return item.lastError ?? "Transcription failed";
  if (item.status === "cancelled") return "Cancelled recording";
  if (item.flags.includes("no_speech")) return "No speech detected";
  return "No text";
}

function StatusChip({ item }: { item: DictationSummary }) {
  if (item.status === "delivered" || item.status === "ready") return null;
  const cls = item.status === "failed" ? "bad" : item.status === "recording" ? "accent" : isProcessing(item.status) ? "warn" : "";
  return <span className={`chip ${cls}`}>{STATUS_LABEL[item.status]}</span>;
}
