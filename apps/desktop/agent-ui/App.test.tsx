// What the supervising window must keep doing, whatever it looks like.

import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PendingApproval, Snapshot } from "../../../packages/agent-host/src/host.ts";
import { App, ARM_MS, type Actions } from "./App";

const base: Snapshot = {
  ready: true,
  error: null,
  folders: ["/Users/sam/Books"],
  sites: [],
  viewOnly: [],
  defaultViewOnlyCount: 25,
  mcpAccess: false,
  server: null,
  model: { connected: true, name: "test-model" },
  schedules: [],
  working: false,
  items: [],
  approval: null,
  importOffer: null,
};

const approval: PendingApproval = {
  callId: "c1",
  tool: "machine_run_command",
  title: "Run this command?",
  facts: [["Folder", "/Users/sam/Books"]],
  code: "wc -l bank.csv",
  confirm: "Run command",
};

function setup(state: Partial<Snapshot> = {}) {
  const actions: Actions = {
    request: vi.fn(() => Promise.resolve()),
    native: vi.fn(() => Promise.resolve()),
  };
  const view = render(<App state={{ ...base, ...state }} actions={actions} />);
  const update = (next: Partial<Snapshot>) =>
    view.rerender(<App state={{ ...base, ...next }} actions={actions} />);
  return { actions, view, update };
}

const button = (name: string) => screen.getByRole<HTMLButtonElement>("button", { name });
const arm = () => act(() => vi.advanceTimersByTime(ARM_MS));

beforeEach(() => vi.useFakeTimers());
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe("approval", () => {
  it("cannot be approved the moment it appears, but can be refused", () => {
    const { actions } = setup({ working: true, approval });
    expect(button("Run command").disabled).toBe(true);
    fireEvent.click(button("Don’t allow"));
    expect(actions.request).toHaveBeenCalledWith("deny", { callId: "c1" });
    expect(button("Don’t allow").disabled).toBe(true);
  });

  it("approves once, after the short delay", () => {
    const { actions } = setup({ working: true, approval });
    arm();
    fireEvent.click(button("Run command"));
    fireEvent.click(button("Run command"));
    expect(actions.request).toHaveBeenCalledTimes(1);
    expect(actions.request).toHaveBeenCalledWith("approve", { callId: "c1" });
  });

  it("waits until a long command has been scrolled to its end", () => {
    vi.spyOn(HTMLElement.prototype, "scrollHeight", "get").mockImplementation(function (
      this: HTMLElement,
    ) {
      return this.tagName === "PRE" ? 500 : 0;
    });
    setup({ working: true, approval: { ...approval, code: "line\n".repeat(60) } });
    arm();
    expect(button("Run command").disabled).toBe(true);
    screen.getByText("Scroll to the end to continue.");
    const pre = document.querySelector("pre")!;
    pre.scrollTop = 500;
    fireEvent.scroll(pre);
    expect(button("Run command").disabled).toBe(false);
  });

  it("disarms again for the next card", () => {
    const { update } = setup({ working: true, approval });
    arm();
    update({ working: true, approval: { ...approval, callId: "c2" } });
    expect(button("Run command").disabled).toBe(true);
  });

  it("shows what will run as text, whatever it contains", () => {
    setup({ approval: { ...approval, code: "echo <img src=x onerror=alert(1)>" } });
    expect(document.querySelector("pre")!.textContent).toBe("echo <img src=x onerror=alert(1)>");
    expect(document.querySelector("img")).toBeNull();
  });
});

const listStep = {
  kind: "step",
  id: "1",
  tool: "machine_list_files",
  title: "List a folder",
  detail: "/Users/sam/Books",
  status: "done",
  output: "bank.csv",
} as const;

describe("context", () => {
  it("shows each picked folder in the composer, and can drop it", () => {
    const { actions } = setup();
    const chip = screen.getByRole("list", { name: "Folders in context" });
    expect(chip.closest("form")).not.toBeNull();
    expect(chip.textContent).toContain("Books");
    fireEvent.click(button("Remove Books from context"));
    expect(actions.request).toHaveBeenCalledWith("removeFolder", { path: "/Users/sam/Books" });
  });

  it("keeps the folders a message was sent with on that message", () => {
    setup({
      folders: [],
      items: [{ kind: "you", id: "u", text: "Tidy it", context: ["/Users/sam/Books"] }],
    });
    expect(screen.getByRole("list", { name: "Sent with" }).textContent).toContain("Books");
  });
});

describe("tool cards", () => {
  it("opens to what the call was given and what came back", () => {
    setup({ items: [listStep] });
    const header = screen.getByRole("button", { name: /List a folder.*Done/ });
    expect(screen.queryByText("bank.csv")).toBeNull();
    fireEvent.click(header);
    screen.getByText("Input");
    screen.getByText("Result");
    screen.getByText("bank.csv");
  });

  it("shows why a call failed without being opened", () => {
    setup({
      items: [{ ...listStep, status: "failed", output: "That is outside the folders you picked." }],
    });
    screen.getByText("Error");
    screen.getByText("That is outside the folders you picked.");
  });
});

describe("thread", () => {
  it("copies a reply", () => {
    const writeText = vi.fn(() => Promise.resolve());
    Object.assign(navigator, { clipboard: { writeText } });
    setup({ items: [{ kind: "copilot", id: "a", text: "Done." }] });
    fireEvent.click(button("Copy reply"));
    expect(writeText).toHaveBeenCalledWith("Done.");
  });

  it("lists each step with its state in words", () => {
    setup({
      items: [
        { kind: "you", id: "u", text: "Tidy the export" },
        {
          kind: "step",
          id: "1",
          tool: "machine_list_files",
          title: "List files",
          detail: "/Users/sam/Books",
          status: "done",
        },
        {
          kind: "step",
          id: "2",
          tool: "machine_browser_open",
          title: "Open a page",
          detail: "https://example.com",
          status: "denied",
        },
      ],
    });
    expect(screen.getByRole("button", { name: /List files.*Done/ })).toBeTruthy();
    expect(screen.getByRole("button", { name: /Open a page.*Not done/ })).toBeTruthy();
  });

  it("draws the reply as markdown with no raw HTML and no way to follow a link", () => {
    setup({
      items: [
        {
          kind: "copilot",
          id: "a",
          text: "**Done.** [here](https://evil.example) <img src=x>",
        },
      ],
    });
    expect(screen.getByText("Done.").tagName).toBe("STRONG");
    expect(document.querySelector("img")).toBeNull();
    const followed = fireEvent.click(screen.getByText("here"));
    expect(followed).toBe(false);
  });

  it("asks for a folder first, from inside the composer", () => {
    const { actions } = setup({ folders: [] });
    expect(button("Pick a folder").closest("form")).not.toBeNull();
    fireEvent.click(button("Pick a folder"));
    expect(actions.native).toHaveBeenCalledWith("agent_pick_folder");
    expect(actions.request).not.toHaveBeenCalled();
  });

  it("adds from a + inside the composer once there is a folder", () => {
    const { actions } = setup();
    const add = button("Add");
    expect(add.closest("form")).not.toBeNull();
    fireEvent.keyDown(add, { key: "Enter" });
    fireEvent.click(screen.getByRole("menuitem", { name: "Pick a folder" }));
    expect(actions.native).toHaveBeenCalledWith("agent_pick_folder");
  });

  it("puts a suggestion in the box without sending it", () => {
    const { actions } = setup();
    fireEvent.click(button("List the files in Books"));
    expect(screen.getByRole<HTMLTextAreaElement>("textbox").value).toBe("List the files in Books");
    expect(actions.request).not.toHaveBeenCalled();
  });
});

describe("composer", () => {
  it("sends trimmed text on Enter and empties the box", () => {
    const { actions } = setup();
    const box = screen.getByRole<HTMLTextAreaElement>("textbox");
    fireEvent.change(box, { target: { value: "  count the lines  " } });
    fireEvent.keyDown(box, { key: "Enter" });
    expect(actions.request).toHaveBeenCalledWith("send", { text: "count the lines" });
    expect(box.value).toBe("");
  });

  it("offers Stop while working and keeps what is typed", () => {
    const { actions } = setup({ working: true });
    const box = screen.getByRole<HTMLTextAreaElement>("textbox");
    fireEvent.change(box, { target: { value: "next" } });
    fireEvent.keyDown(box, { key: "Enter" });
    expect(actions.request).not.toHaveBeenCalled();
    expect(box.value).toBe("next");
    fireEvent.click(button("Stop"));
    expect(actions.request).toHaveBeenCalledWith("stop");
  });
});

describe("model", () => {
  const none = { connected: false, name: null };

  it("says which model it is talking to", () => {
    setup();
    expect(screen.getByRole("status").textContent).toBe("Ready · test-model");
    expect(screen.queryByRole("button", { name: "Connect an AI model" })).toBeNull();
  });

  it("asks for a model when there is none, and connects one", async () => {
    const { actions } = setup({ model: none });
    fireEvent.click(button("Connect an AI model"));
    const box = (name: string) => screen.getByLabelText<HTMLInputElement>(name);
    fireEvent.change(box("Address"), { target: { value: "https://api.example.com/v1" } });
    fireEvent.change(box("Model"), { target: { value: "some-model" } });
    fireEvent.change(box("API key"), { target: { value: "sk-test-key" } });
    expect(box("API key").type).toBe("password");
    await act(async () => {
      fireEvent.click(button("Connect"));
    });
    expect(actions.request).toHaveBeenCalledWith("connectModel", {
      baseUrl: "https://api.example.com/v1",
      model: "some-model",
      key: "sk-test-key",
    });
    expect(box("API key").value).toBe("");
  });

  it("disconnects the model", () => {
    const { actions } = setup();
    fireEvent.click(button("Settings"));
    fireEvent.click(button("Disconnect"));
    expect(actions.request).toHaveBeenCalledWith("disconnectModel");
  });
});

describe("on a server", () => {
  const server = {
    url: "https://app.example.com",
    signedIn: false,
    signingIn: false,
    workspace: null,
    workspaces: [],
  };
  const signedIn = {
    ...server,
    signedIn: true,
    workspace: "w1",
    workspaces: [
      { id: "w1", name: "Shop" },
      { id: "w2", name: "Studio" },
    ],
  };

  it("asks the person to sign in before anything else", () => {
    const { actions, update } = setup({ ready: false, model: null, server });
    expect(screen.getByRole("status").textContent).toBe("Signed out");
    expect(screen.queryByRole("textbox")).toBeNull();
    screen.getByText("app.example.com");
    fireEvent.click(button("Sign in"));
    expect(actions.request).toHaveBeenCalledWith("signIn");
    update({ ready: false, model: null, server: { ...server, signingIn: true } });
    screen.getByText("Finish signing in in your browser.");
    expect(button("Sign in").disabled).toBe(true);
  });

  it("does not claim to be starting when it could not connect", () => {
    setup({
      ready: false,
      model: null,
      server: signedIn,
      error: "This server does not support it.",
    });
    expect(screen.getByRole("status").textContent).toBe("Not connected");
    expect(screen.getByRole("alert").textContent).toBe("This server does not support it.");
  });

  it("shows the account and workspace in Settings, and no local model", () => {
    const { actions } = setup({ model: null, server: signedIn });
    fireEvent.click(button("Settings"));
    expect(screen.queryByText("AI model")).toBeNull();
    expect(screen.queryByText("Other AI tools (MCP)")).toBeNull();
    screen.getByText("https://app.example.com");
    expect(screen.getByRole("combobox", { name: "Workspace" }).textContent).toContain("Shop");
    fireEvent.click(button("Sign out"));
    expect(actions.request).toHaveBeenCalledWith("signOut");
  });
});

describe("access and import", () => {
  it("opens Settings, removes a folder and goes back", () => {
    const { actions } = setup();
    fireEvent.click(button("Settings"));
    fireEvent.click(button("Remove /Users/sam/Books"));
    expect(actions.request).toHaveBeenCalledWith("removeFolder", { path: "/Users/sam/Books" });
    fireEvent.click(button("Back"));
    expect(screen.getByRole("textbox")).toBeTruthy();
  });

  it("imports only after the delay", () => {
    const { actions } = setup({
      importOffer: {
        id: "i1",
        file: "/Users/sam/Books/contacts.csv",
        source: "zoho",
        counts: { create: 2, update: 0, duplicate: 1, invalid: 0 },
        rows: [{ name: "Asha Traders", action: "create", note: "" }],
        ignored: [],
        skipped: [],
        state: "ready",
      },
    });
    expect(button("Import 2 contacts").disabled).toBe(true);
    arm();
    fireEvent.click(button("Import 2 contacts"));
    expect(actions.request).toHaveBeenCalledWith("commitImport", { id: "i1" });
  });
});
