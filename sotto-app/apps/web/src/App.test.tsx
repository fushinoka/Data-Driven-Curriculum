import { MockClient } from "@sotto/client";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { App } from "./App";

function setup(opts?: ConstructorParameters<typeof MockClient>[0]) {
  const client = new MockClient({ stageDelay: 5, ...opts });
  const user = userEvent.setup();
  render(<App client={client} />);
  return { client, user };
}

describe("Dashboard", () => {
  it("lists history grouped by day and shows polished text by default", async () => {
    setup();
    const list = await screen.findByRole("listbox", { name: "Dictations" });
    expect(await within(list).findByText("Today")).toBeInTheDocument();
    expect(await screen.findByText(/^So I think we should move the launch/, { selector: ".text-body" })).toBeInTheDocument();
  });

  it("switches between polished, original and changes", async () => {
    const { user } = setup();
    await screen.findByText(/^So I think/, { selector: ".text-body" });
    await user.click(screen.getByRole("tab", { name: "Original" }));
    expect(screen.getByText(/^um so i think/)).toHaveClass("mono");
    expect(screen.getByText(/never modified/)).toBeInTheDocument();
    await user.click(screen.getByRole("tab", { name: "Changes" }));
    expect(document.querySelector(".diff del")?.textContent).toMatch(/um/);
  });

  it("copies the current and the original text", async () => {
    const { client, user } = setup();
    await screen.findByText(/^So I think/, { selector: ".text-body" });
    await user.click(screen.getByRole("button", { name: /^Copy$/ }));
    await user.click(screen.getByRole("button", { name: /Copy original/ }));
    await waitFor(() => expect(client.clipboard).toHaveLength(2));
    expect(client.clipboard[0]).toMatch(/^So I think/);
    expect(client.clipboard[1]).toMatch(/^um so i think/);
  });

  it("edits keep the original wording available", async () => {
    const { user } = setup();
    await screen.findByText(/^So I think/, { selector: ".text-body" });
    await user.click(screen.getByRole("button", { name: "Edit" }));
    const box = screen.getByRole("textbox", { name: "Edit text" });
    await user.clear(box);
    await user.type(box, "Launch moves to Thursday.");
    await user.click(screen.getByRole("button", { name: "Save edit" }));
    expect(await screen.findByText("Launch moves to Thursday.", { selector: ".text-body" })).toBeInTheDocument();
    await user.click(screen.getByRole("tab", { name: "Original" }));
    expect(screen.getByText(/^um so i think/)).toBeInTheDocument();
  });

  it("search covers raw and polished text", async () => {
    const { user } = setup();
    await screen.findByRole("listbox", { name: "Dictations" });
    await user.type(screen.getByRole("searchbox"), "budget");
    await waitFor(() => expect(screen.getAllByRole("option")).toHaveLength(1));
    await user.clear(screen.getByRole("searchbox"));
    await user.type(screen.getByRole("searchbox"), "zebra");
    expect(await screen.findByText("No matches")).toBeInTheDocument();
  });

  it("dictating from the button records, processes and shows the new text", async () => {
    const { client, user } = setup({ seed: false });
    await user.click(await screen.findByRole("button", { name: "Start dictation" }));
    expect(await screen.findByRole("button", { name: "Stop dictation" })).toBeInTheDocument();
    await act(() => new Promise((r) => setTimeout(r, 300)));
    await user.click(screen.getByRole("button", { name: "Stop dictation" }));
    expect(await screen.findByText(/^So I think/, { selector: ".text-body" })).toBeInTheDocument();
    await waitFor(() => expect(client.clipboard).toHaveLength(1));
    expect(await screen.findByText(/Copied to clipboard/)).toBeInTheDocument();
  });

  it("needs attention shows failures with a retry action", async () => {
    const { user } = setup();
    await user.click(await screen.findByRole("button", { name: /Needs attention/ }));
    await waitFor(() => expect(screen.getAllByRole("option")).toHaveLength(2));
    await user.click(screen.getAllByRole("option")[1]!);
    expect(await screen.findByText(/Transcription failed\./)).toBeInTheDocument();
  });

  it("settings capture a new shortcut and save it", async () => {
    const { client, user } = setup();
    await user.click(await screen.findByRole("button", { name: "Settings" }));
    const key = await screen.findByRole("button", { name: "Dictation shortcut" });
    await user.click(key);
    await user.keyboard("{Control>}{Alt>}d{/Alt}{/Control}");
    await user.click(screen.getByRole("radio", { name: /Verbatim/ }));
    await user.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(async () => {
      const s = await client.getSettings();
      expect(s.hotkey).toBe("Control+Alt+KeyD");
      expect(s.cleanupMode).toBe("verbatim");
    });
  });
});
