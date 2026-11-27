import type { AppStatus, CoreEvent, NoticeLevel, RecorderState, SottoClient } from "@sotto/client";
import { useCallback, useEffect, useRef, useState } from "react";

export interface Toast {
  id: number;
  level: NoticeLevel;
  message: string;
}

const IDLE: RecorderState = { phase: "idle", dictationId: null, startedAt: null };

/** App-wide state derived from the core's status and event stream. */
export function useSotto(client: SottoClient) {
  const [status, setStatus] = useState<AppStatus | null>(null);
  const [recorder, setRecorder] = useState<RecorderState>(IDLE);
  const [capturedMs, setCapturedMs] = useState(0);
  const [levels, setLevels] = useState<number[]>([]);
  const [toasts, setToasts] = useState<Toast[]>([]);
  /** Bumps whenever any dictation changes; views refetch on change. */
  const [revision, setRevision] = useState(0);
  const toastId = useRef(0);
  const statusTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);

  const refreshStatus = useCallback(() => {
    clearTimeout(statusTimer.current);
    statusTimer.current = setTimeout(() => {
      client.appStatus().then(setStatus).catch(() => {});
    }, 120);
  }, [client]);

  const pushToast = useCallback((level: NoticeLevel, message: string) => {
    const id = ++toastId.current;
    setToasts((t) => [...t.slice(-3), { id, level, message }]);
    setTimeout(() => setToasts((t) => t.filter((x) => x.id !== id)), level === "error" ? 8000 : 4000);
  }, []);

  const dismissToast = useCallback((id: number) => setToasts((t) => t.filter((x) => x.id !== id)), []);

  useEffect(() => {
    client
      .appStatus()
      .then((s) => {
        setStatus(s);
        setRecorder(s.recorder);
      })
      .catch((e) => pushToast("error", String(e)));
  }, [client, pushToast]);

  useEffect(
    () =>
      client.onEvent((e: CoreEvent) => {
        switch (e.type) {
          case "recorder": {
            const { type: _type, ...state } = e;
            setRecorder(state);
            if (state.phase === "recording") {
              setCapturedMs(0);
              setLevels([]);
            }
            refreshStatus();
            break;
          }
          case "level":
            setCapturedMs(e.capturedMs);
            setLevels((l) => [...l.slice(-23), e.rms]);
            break;
          case "dictationUpdated":
            setRevision((r) => r + 1);
            refreshStatus();
            break;
          case "delivered":
            pushToast("success", `Copied to clipboard - “${e.preview}”`);
            break;
          case "model": {
            const { type: _type, ...model } = e;
            setStatus((s) => (s ? { ...s, model } : s));
            break;
          }
          case "notice":
            pushToast(e.level, e.message);
            break;
        }
      }),
    [client, pushToast, refreshStatus],
  );

  return { status, setStatus, refreshStatus, recorder, capturedMs, levels, toasts, pushToast, dismissToast, revision, setRevision };
}
