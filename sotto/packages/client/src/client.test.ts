import { describe, expect, it, vi } from "vitest";
import { acceleratorFromEvent, formatAccelerator } from "./accelerator";
import type { CoreEvent } from "./generated/index";
import { MockClient } from "./mock";

const key = (code: string, mods: Partial<{ ctrlKey: boolean; altKey: boolean; shiftKey: boolean; metaKey: boolean }> = {}) => ({
  code,
  ctrlKey: false,
  altKey: false,
  shiftKey: false,
  metaKey: false,
  ...mods,
});

describe("accelerators", () => {
  it("builds Tauri accelerators from key events", () => {
    expect(acceleratorFromEvent(key("Space", { ctrlKey: true, shiftKey: true }), false)).toEqual({
      kind: "ok",
      accelerator: "Control+Shift+Space",
    });
    expect(acceleratorFromEvent(key("KeyD", { metaKey: true, altKey: true }), true)).toEqual({
      kind: "ok",
      accelerator: "Alt+Command+KeyD",
    });
    expect(acceleratorFromEvent(key("F9"), false)).toEqual({ kind: "ok", accelerator: "F9" });
  });

  it("waits for a non-modifier key and rejects unsafe bindings", () => {
    expect(acceleratorFromEvent(key("ShiftLeft", { shiftKey: true }), false).kind).toBe("pending");
    expect(acceleratorFromEvent(key("KeyA"), false).kind).toBe("error");
    expect(acceleratorFromEvent(key("Escape", { ctrlKey: true }), false).kind).toBe("error");
    expect(acceleratorFromEvent(key("Space", { metaKey: true }), true).kind).toBe("error");
  });

  it("formats accelerators for display", () => {
    expect(formatAccelerator("Control+Shift+Space", false)).toBe("Ctrl + Shift + Space");
    expect(formatAccelerator("Control+Alt+Space", true)).toBe("⌃⌥Space");
    expect(formatAccelerator("Alt+KeyD", false)).toBe("Alt + D");
  });
});

describe("MockClient", () => {
  it("records, processes and delivers a dictation keeping raw and polished text", async () => {
    vi.useFakeTimers();
    const client = new MockClient({ seed: false, stageDelay: 10 });
    const events: CoreEvent[] = [];
    client.onEvent((e) => events.push(e));

    await client.startDictation();
    expect((await client.appStatus()).recorder.phase).toBe("recording");
    await vi.advanceTimersByTimeAsync(1000);
    await client.stopDictation();
    await vi.advanceTimersByTimeAsync(100);

    const [item] = await client.listDictations({ search: null, view: "all", limit: null, before: null });
    expect(item?.status).toBe("delivered");
    const detail = await client.getDictation(item!.id);
    expect(detail.rawText).toMatch(/^um so i think/);
    expect(detail.currentText).toMatch(/^So I think/);
    expect(client.clipboard).toEqual([detail.currentText]);
    const statuses = events.flatMap((e) => (e.type === "dictationUpdated" ? [e.status] : []));
    expect(statuses).toEqual(["recording", "queued", "transcribing", "transcribed", "polishing", "ready", "delivered"]);
    expect(events.some((e) => e.type === "level")).toBe(true);
    vi.useRealTimers();
  });

  it("searches raw and edited text, and edits keep the original", async () => {
    const client = new MockClient();
    const all = await client.listDictations({ search: null, view: "all", limit: null, before: null });
    expect(all.length).toBe(4);
    const hits = await client.listDictations({ search: "budget", view: "all", limit: null, before: null });
    expect(hits).toHaveLength(1);
    const d = await client.saveEdit(hits[0]!.id, "Email Priya about the Q3 budget.");
    expect(d.currentText).toBe("Email Priya about the Q3 budget.");
    expect(d.rawText).toMatch(/^remind me/);
    expect(d.dictation.flags).toContain("edited");
    const attention = await client.listDictations({ search: null, view: "needs_attention", limit: null, before: null });
    expect(attention.map((a) => a.status).sort()).toEqual(["failed", "ready"]);
  });
});
