/**
 * Global-shortcut accelerators use Tauri's syntax: modifiers joined with "+",
 * then a key named like `KeyboardEvent.code` ("Control+Shift+Space").
 */

const MODIFIER_CODES = new Set([
  "ShiftLeft",
  "ShiftRight",
  "ControlLeft",
  "ControlRight",
  "AltLeft",
  "AltRight",
  "MetaLeft",
  "MetaRight",
  "OSLeft",
  "OSRight",
]);

/** Keys that must not be bound globally on their own or with modifiers. */
const RESERVED = new Set(["Escape", "Tab", "CapsLock", "Backspace", "Enter"]);

export interface KeyLike {
  code: string;
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  metaKey: boolean;
}

export type CaptureResult =
  | { kind: "pending" }
  | { kind: "ok"; accelerator: string }
  | { kind: "error"; message: string };

/** Turn a keydown into an accelerator, or explain why it can't be used. */
export function acceleratorFromEvent(e: KeyLike, isMac: boolean): CaptureResult {
  if (MODIFIER_CODES.has(e.code)) return { kind: "pending" };
  if (RESERVED.has(e.code)) return { kind: "error", message: `${e.code} is reserved.` };
  const mods: string[] = [];
  if (e.ctrlKey) mods.push("Control");
  if (e.altKey) mods.push("Alt");
  if (e.shiftKey) mods.push("Shift");
  if (e.metaKey) mods.push(isMac ? "Command" : "Super");
  const isFunctionKey = /^F\d{1,2}$/.test(e.code);
  if (mods.length === 0 && !isFunctionKey) {
    return { kind: "error", message: "Add at least one modifier (Ctrl, Alt, Shift or ⌘)." };
  }
  if (isMac && e.metaKey && !e.ctrlKey && !e.altKey && ["Space", "KeyQ", "KeyW", "Tab"].includes(e.code)) {
    return { kind: "error", message: "That shortcut is reserved by macOS." };
  }
  return { kind: "ok", accelerator: [...mods, e.code].join("+") };
}

const KEY_LABELS: Record<string, string> = {
  Space: "Space",
  Backquote: "`",
  Comma: ",",
  Period: ".",
  Slash: "/",
  Semicolon: ";",
  Quote: "'",
  BracketLeft: "[",
  BracketRight: "]",
  Backslash: "\\",
  Minus: "-",
  Equal: "=",
};

/** Human-friendly label: "Control+Shift+Space" → "Ctrl + Shift + Space" (or ⌃⇧Space on macOS). */
export function formatAccelerator(accelerator: string, isMac: boolean): string {
  const parts = accelerator.split("+").filter(Boolean);
  const label = (p: string) => {
    const mac: Record<string, string> = { Control: "⌃", Alt: "⌥", Option: "⌥", Shift: "⇧", Command: "⌘", Super: "⌘", CommandOrControl: "⌘" };
    const other: Record<string, string> = { Control: "Ctrl", Alt: "Alt", Shift: "Shift", Super: "Win", Command: "Win", CommandOrControl: "Ctrl" };
    const map = isMac ? mac : other;
    if (map[p]) return map[p];
    if (/^Key[A-Z]$/.test(p)) return p.slice(3);
    if (/^Digit\d$/.test(p)) return p.slice(5);
    return KEY_LABELS[p] ?? p;
  };
  return parts.map(label).join(isMac ? "" : " + ");
}
