import type { DictationSummary, ListView, SottoClient } from "@sotto/client";
import { useCallback, useEffect, useRef, useState } from "react";
import { DetailPane } from "./components/DetailPane";
import { HistoryList } from "./components/HistoryList";
import { Hud } from "./components/Hud";
import { SettingsDialog } from "./components/SettingsDialog";
import { Sidebar } from "./components/Sidebar";
import { useSotto } from "./useSotto";

export function App({ client }: { client: SottoClient }) {
  if (typeof location !== "undefined" && location.hash.startsWith("#/hud")) return <Hud client={client} />;
  return <Dashboard client={client} />;
}

function Dashboard({ client }: { client: SottoClient }) {
  const s = useSotto(client);
  const [view, setView] = useState<ListView>("all");
  const [search, setSearch] = useState("");
  const [items, setItems] = useState<DictationSummary[]>([]);
  const [loading, setLoading] = useState(true);
  const [attention, setAttention] = useState(0);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const searchRef = useRef<HTMLInputElement>(null);
  const wide = () => typeof window === "undefined" || window.innerWidth > 760;

  useEffect(() => {
    let cancelled = false;
    const t = setTimeout(
      () => {
        client
          .listDictations({ search: search.trim() || null, view, limit: 300, before: null })
          .then((rows) => {
            if (cancelled) return;
            setItems(rows);
            setLoading(false);
            setSelectedId((sel) => (sel && rows.some((r) => r.id === sel) ? sel : wide() ? (rows[0]?.id ?? null) : null));
          })
          .catch((e) => s.pushToast("error", String(e)));
      },
      search ? 150 : 0,
    );
    return () => {
      cancelled = true;
      clearTimeout(t);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [client, view, search, s.revision]);

  useEffect(() => {
    client
      .listDictations({ search: null, view: "needs_attention", limit: 300, before: null })
      .then((r) => setAttention(r.length))
      .catch(() => {});
  }, [client, s.revision]);

  // Follow a new recording so its progress is visible.
  useEffect(() => {
    if (s.recorder.phase === "recording" && s.recorder.dictationId) {
      setView("all");
      setSearch("");
      setSelectedId(s.recorder.dictationId);
    }
  }, [s.recorder]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const typing = (e.target as HTMLElement).closest("input, textarea, select, [contenteditable]");
      if ((e.key === "/" && !typing) || (e.key === "f" && (e.metaKey || e.ctrlKey))) {
        e.preventDefault();
        searchRef.current?.focus();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const dictate = useCallback(() => {
    void (s.recorder.phase === "recording" ? client.stopDictation() : client.startDictation());
  }, [client, s.recorder.phase]);

  const copy = useCallback(
    (id: string, original: boolean) =>
      client
        .copyDictation(id, original ? "original" : "current")
        .then(() => s.pushToast("success", original ? "Original wording copied." : "Copied to clipboard."))
        .catch((e) => s.pushToast("error", String(e))),
    [client, s],
  );

  const model = s.status?.model;
  return (
    <div className={`app${selectedId ? " has-selection" : ""}`}>
      <Sidebar
        status={s.status}
        recorder={s.recorder}
        capturedMs={s.capturedMs}
        levels={s.levels}
        view={view}
        attention={attention}
        onView={(v) => {
          setView(v);
          setSelectedId(null);
        }}
        onDictate={dictate}
        onSettings={() => setSettingsOpen(true)}
      />
      <HistoryList
        ref={searchRef}
        items={items}
        loading={loading}
        view={view}
        search={search}
        selectedId={selectedId}
        onSearch={setSearch}
        onSelect={setSelectedId}
        onCopy={copy}
      />
      <main className="detail-pane">
        {model && model.state !== "ready" && model.state !== "loading" && (
          <div className={`banner ${model.state === "error" ? "bad" : ""}`} role="alert">
            <span className="grow">
              {model.state === "error" ? (
                <>The speech model failed to load: {model.error}</>
              ) : (
                <>
                  <strong>No speech model yet.</strong> Run <code>pnpm model:download base.en</code> once, then reload. Dictations
                  you record now are saved and transcribed as soon as it's ready.
                </>
              )}
            </span>
            <button className="btn" onClick={() => client.reloadModel()}>
              Reload
            </button>
          </div>
        )}
        {s.status?.hotkeyError && (
          <div className="banner bad" role="alert">
            <span className="grow">{s.status.hotkeyError}</span>
            <button className="btn" onClick={() => setSettingsOpen(true)}>
              Change shortcut
            </button>
          </div>
        )}
        {selectedId ? (
          <DetailPane
            client={client}
            id={selectedId}
            revision={s.revision}
            onToast={s.pushToast}
            onBack={() => setSelectedId(null)}
          />
        ) : (
          <div className="empty" style={{ height: "100%" }}>
            <h3>Speak softly. Keep everything.</h3>
            <p>Select a dictation to see the polished text, the untouched original, and what changed.</p>
          </div>
        )}
      </main>

      {settingsOpen && (
        <SettingsDialog
          client={client}
          status={s.status}
          onClose={() => setSettingsOpen(false)}
          onSaved={s.setStatus}
          onToast={s.pushToast}
        />
      )}

      <div className="toasts" aria-live="polite">
        {s.toasts.map((t) => (
          <div key={t.id} className="toast" role={t.level === "error" ? "alert" : "status"} onClick={() => s.dismissToast(t.id)}>
            <span className={`dot ${t.level === "error" ? "bad" : t.level === "warning" ? "warn" : "ok"}`} style={{ marginTop: 5 }} />
            <span>{t.message}</span>
          </div>
        ))}
      </div>
    </div>
  );
}
