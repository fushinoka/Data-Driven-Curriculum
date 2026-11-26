import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { SottoClient } from "./client";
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

const EVENT = "sotto://event";

/** Talks to the Rust core through Tauri IPC (see apps/desktop/src-tauri/src/commands.rs). */
export class TauriClient implements SottoClient {
  readonly kind = "tauri" as const;

  appStatus() {
    return invoke<AppStatus>("app_status");
  }
  startDictation() {
    return invoke<void>("start_dictation");
  }
  stopDictation() {
    return invoke<void>("stop_dictation");
  }
  toggleDictation() {
    return invoke<void>("toggle_dictation");
  }
  cancelDictation() {
    return invoke<void>("cancel_dictation");
  }
  listDictations(query: ListQuery) {
    return invoke<DictationSummary[]>("list_dictations", { query });
  }
  getDictation(id: string) {
    return invoke<DictationDetail>("get_dictation", { id });
  }
  copyDictation(id: string, variant: CopyVariant) {
    return invoke<void>("copy_dictation", { id, variant });
  }
  copyLast() {
    return invoke<void>("copy_last");
  }
  saveEdit(id: string, text: string) {
    return invoke<DictationDetail>("save_edit", { id, text });
  }
  restoreRevision(id: string, revisionId: string) {
    return invoke<DictationDetail>("restore_revision", { id, revisionId });
  }
  retryDictation(id: string) {
    return invoke<void>("retry_dictation", { id });
  }
  setStarred(id: string, starred: boolean) {
    return invoke<void>("set_starred", { id, starred });
  }
  trashDictation(id: string) {
    return invoke<void>("trash_dictation", { id });
  }
  restoreDictation(id: string) {
    return invoke<void>("restore_dictation", { id });
  }
  readAudio(id: string) {
    return invoke<ArrayBuffer>("read_audio", { id });
  }
  getSettings() {
    return invoke<Settings>("get_settings");
  }
  updateSettings(settings: Settings) {
    return invoke<AppStatus>("update_settings", { settings });
  }
  listInputDevices() {
    return invoke<InputDevice[]>("list_input_devices");
  }
  reloadModel() {
    return invoke<void>("reload_model");
  }
  onEvent(handler: (event: CoreEvent) => void) {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void listen<CoreEvent>(EVENT, (e) => handler(e.payload)).then((fn) => {
      if (disposed) fn();
      else unlisten = fn;
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }
}
