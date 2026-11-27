import type {
  AppStatus,
  CopyVariant,
  CoreEvent,
  DictationDetail,
  DictationSummary,
  InputDevice,
  ListQuery,
  Settings,
} from "./generated/index";
import { MockClient } from "./mock";
import { TauriClient } from "./tauri";

/**
 * Everything the UI can ask of the Sotto core. One implementation talks to the
 * desktop shell over Tauri IPC; another runs entirely in the browser for
 * development, demos and tests. Future mobile shells add their own transport.
 */
export interface SottoClient {
  readonly kind: "tauri" | "mock";
  appStatus(): Promise<AppStatus>;
  startDictation(): Promise<void>;
  stopDictation(): Promise<void>;
  toggleDictation(): Promise<void>;
  cancelDictation(): Promise<void>;
  listDictations(query: ListQuery): Promise<DictationSummary[]>;
  getDictation(id: string): Promise<DictationDetail>;
  copyDictation(id: string, variant: CopyVariant): Promise<void>;
  copyLast(): Promise<void>;
  saveEdit(id: string, text: string): Promise<DictationDetail>;
  restoreRevision(id: string, revisionId: string): Promise<DictationDetail>;
  retryDictation(id: string): Promise<void>;
  setStarred(id: string, starred: boolean): Promise<void>;
  trashDictation(id: string): Promise<void>;
  restoreDictation(id: string): Promise<void>;
  /** WAV bytes of the recording. */
  readAudio(id: string): Promise<ArrayBuffer>;
  getSettings(): Promise<Settings>;
  updateSettings(settings: Settings): Promise<AppStatus>;
  listInputDevices(): Promise<InputDevice[]>;
  reloadModel(): Promise<void>;
  /** Subscribe to core events. Returns an unsubscribe function. */
  onEvent(handler: (event: CoreEvent) => void): () => void;
}

export function isTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

let singleton: SottoClient | undefined;

/** The Tauri client inside the desktop app, otherwise the in-browser mock. */
export function createClient(): SottoClient {
  singleton ??= isTauri() ? new TauriClient() : new MockClient();
  return singleton;
}
