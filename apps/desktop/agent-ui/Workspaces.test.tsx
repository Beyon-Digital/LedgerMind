import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { today, type About, type Notice, type Shell, type View } from "./shell";
import { Workspaces } from "./Workspaces";

beforeAll(() => {
  // What Radix's Select asks of a browser and jsdom does not have.
  Element.prototype.hasPointerCapture ??= () => false;
  Element.prototype.scrollIntoView ??= () => undefined;
});
afterEach(() => {
  cleanup();
  window.history.replaceState(null, "", "/");
});

const base: View = {
  current: "this-computer",
  unreachable: false,
  places: [
    { id: "this-computer", name: "Corner shop", server: null, earlier: false },
    { id: "local-1", name: "Side business", server: null, earlier: true },
    { id: "server-1", name: "app.example.com", server: "https://app.example.com" },
  ],
};
const about: About = {
  workspace: "Corner shop",
  made_at: "2026-12-24T10:00:00Z",
  ai_records_key: "included",
};

function setup(view: Partial<View> = {}, over: Partial<Shell> = {}) {
  const now = { ...base, ...view };
  const notice: Notice = { kind: "put_back" };
  const shell: Shell = {
    begin: vi.fn(async () => undefined),
    open: vi.fn(async () => undefined),
    addLocal: vi.fn(async () => now),
    addServer: vi.fn(async () => now),
    remove: vi.fn(async () => now),
    reload: vi.fn(async () => now),
    backup: vi.fn(async () => ({ file: "Corner shop.lmbackup", about })),
    pickBackup: vi.fn(async () => about),
    restore: vi.fn(async () => notice),
    putBack: vi.fn(async () => notice),
    forgetEarlier: vi.fn(async () => null),
    exportBooks: vi.fn(async () => ({ folder: "Corner shop export" })),
    removeBooks: vi.fn(
      async (_: string, workspace: string): Promise<Notice> => ({ kind: "removed", workspace }),
    ),
    ...over,
  };
  const shown = render(<Workspaces view={now} shell={shell} />);
  return { shell, ...shown };
}

const button = (name: string | RegExp) => screen.getByRole<HTMLButtonElement>("button", { name });
const click = async (name: string | RegExp) => {
  await act(async () => {
    fireEvent.click(button(name));
  });
};
const type = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } });
const choose = async (label: string, option: string) => {
  fireEvent.keyDown(screen.getByRole("combobox", { name: label }), { key: "Enter" });
  await act(async () => {
    fireEvent.keyDown(screen.getByRole("option", { name: option }), { key: "Enter" });
  });
};
const alert = () => screen.getByRole("alert").textContent;
const status = () => screen.getByRole("status").textContent;

describe("the list", () => {
  it("marks the open one and opens another with one press", async () => {
    const { shell } = setup();
    expect(screen.getByText("Current").closest("li")?.textContent).toContain("Corner shop");
    expect(screen.queryByRole("button", { name: "Open Corner shop" })).toBeNull();
    await click("Open Side business");
    expect(shell.open).toHaveBeenCalledWith("local-1");
  });

  it("adds a server, or says why it could not", async () => {
    const { shell } = setup(
      {},
      { addServer: vi.fn(() => Promise.reject("Nothing answers at https://other.example.com.")) },
    );
    type("Server address", "other.example.com");
    await click("Connect");
    expect(shell.addServer).toHaveBeenCalledWith("other.example.com");
    expect(alert()).toBe("Nothing answers at https://other.example.com.");
  });

  it("takes a server off with one press, and never books", async () => {
    const { shell } = setup();
    expect(screen.queryByRole("button", { name: "Remove Side business" })).toBeNull();
    await click("Remove app.example.com");
    expect(shell.remove).toHaveBeenCalledWith("server-1");
    expect(shell.removeBooks).not.toHaveBeenCalled();
  });

  it("says when the open server does not answer, and lets another be opened", () => {
    setup({ current: "server-1", unreachable: true });
    expect(alert()).toBe("Can’t reach app.example.com.");
    expect(button("Open Corner shop").disabled).toBe(false);
    expect(button("Open app.example.com").disabled).toBe(false);
  });

  it.each([
    [{ kind: "put_back" }, "status", "The earlier books are back."],
    [
      { kind: "restored", made_at: about.made_at, records: "unreadable" },
      "status",
      /^Restored the books of 24 Dec 2026.*can’t be opened without their key\.$/,
    ],
    [
      { kind: "failed", error: "The disk is full.", kept: true },
      "alert",
      "The disk is full. Your books are as they were.",
    ],
    [{ kind: "failed", error: "The disk is full.", kept: false }, "alert", "The disk is full."],
  ] as const)("says after a restart how it went: %o", (notice, role, words) => {
    setup({ notice });
    expect(screen.getByRole(role)).toHaveProperty(
      "textContent",
      typeof words === "string" ? words : expect.stringMatching(words),
    );
  });
});

describe("setting up new books", () => {
  it("asks before the first start, and fills in what the country is likely to use", async () => {
    const { shell } = setup({ asks_setup: true });
    expect(screen.getByRole("heading").textContent).toBe("Set up your books");
    expect(button("Start").disabled).toBe(true);
    type("Business name", " Corner shop ");
    expect(screen.getByRole("combobox", { name: "Currency" }).textContent).toContain("INR");
    expect(screen.getByRole("combobox", { name: /year starts/ }).textContent).toBe("April");
    await choose("Country", "Australia");
    expect(screen.getByRole("combobox", { name: /year starts/ }).textContent).toBe("July");
    await click("Start");
    expect(shell.begin).toHaveBeenCalledWith("Corner shop", {
      country: "AU",
      currency: "AUD",
      year_start_month: 7,
    });
  });

  it("keeps what the person chose when the country changes", async () => {
    const { shell } = setup({ asks_setup: true });
    type("Business name", "Shop");
    await choose("Currency", "EUR · Euro");
    await choose("Financial year starts in", "October");
    await choose("Country", "United States");
    await click("Start");
    expect(shell.begin).toHaveBeenCalledWith("Shop", {
      country: "US",
      currency: "EUR",
      year_start_month: 10,
    });
  });

  it("can start from a backup or a server instead, and come back", async () => {
    const { shell } = setup({ asks_setup: true });
    await click("Restore a backup");
    expect(screen.getByText(/It includes the key/)).toBeTruthy();
    expect(screen.queryByText(/are kept afterwards/)).toBeNull();
    await click("Restore");
    expect(shell.restore).toHaveBeenCalledWith("this-computer");
    await click("Cancel");
    await click("Use a LedgerMind server");
    expect(screen.getByLabelText("Server address")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /removal of Corner shop/ })).toBeNull();
    await click("Open Corner shop");
    expect(screen.getByRole("heading").textContent).toBe("Set up your books");
    expect(shell.open).not.toHaveBeenCalled();
  });

  it("asks the same of another workspace", async () => {
    const { shell } = setup();
    await click("New workspace on this computer");
    type("Business name", "Second shop");
    await click("Create");
    expect(shell.addLocal).toHaveBeenCalledWith("Second shop", {
      country: "IN",
      currency: "INR",
      year_start_month: 4,
    });
  });
});

describe("the books of a workspace", () => {
  it("opens there when Settings asks, now or while the window is open", async () => {
    window.history.replaceState(null, "", "/#books");
    setup();
    expect(screen.getByRole("heading").textContent).toBe("Corner shop");
    await click("Back");
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("Workspaces");
    await act(async () => {
      window.location.hash = "#books";
      window.dispatchEvent(new HashChangeEvent("hashchange"));
    });
    expect(screen.getByRole("heading").textContent).toBe("Corner shop");
  });

  it("says whether a backup holds the key to AI records", async () => {
    const left: About = { ...about, ai_records_key: "left_out" };
    const { shell } = setup();
    await click("Backup and removal of Corner shop");
    await click("Back up");
    expect(shell.backup).toHaveBeenLastCalledWith("this-computer", true);
    expect(status()).toMatch(/Saved “Corner shop.lmbackup”. It includes the key/);
    vi.mocked(shell.backup).mockResolvedValueOnce({ file: "b", about: left });
    fireEvent.click(screen.getByRole("checkbox"));
    await click("Back up");
    expect(shell.backup).toHaveBeenLastCalledWith("this-computer", false);
    expect(status()).toMatch(/does not include the key.*The books can\./);
  });

  it("says nothing when the person closes the dialog", async () => {
    setup({}, { backup: vi.fn(async () => null), pickBackup: vi.fn(async () => null) });
    await click("Backup and removal of Corner shop");
    await click("Back up");
    await click("Pick a backup to restore");
    expect(screen.queryByRole("status")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(button("Back up").disabled).toBe(false);
  });

  it("shows what a backup is before it replaces anything", async () => {
    const { shell } = setup();
    await click("Backup and removal of Side business");
    await click("Pick a backup to restore");
    expect(shell.restore).not.toHaveBeenCalled();
    expect(screen.getByText(/are kept afterwards/)).toBeTruthy();
    await click("Restore");
    expect(shell.restore).toHaveBeenCalledWith("local-1");
  });

  it("shows why a backup was refused and stays where it was", async () => {
    const refused = "This backup is damaged or incomplete.";
    setup({}, { pickBackup: vi.fn(() => Promise.reject(refused)) });
    await click("Backup and removal of Corner shop");
    await click("Pick a backup to restore");
    expect(alert()).toBe(refused);
    expect(button("Back up")).toBeTruthy();
  });

  it("offers the books from before a restore only where they are kept", async () => {
    const { shell } = setup();
    await click("Backup and removal of Corner shop");
    expect(screen.queryByRole("button", { name: "Put back" })).toBeNull();
    await click("Back");
    await click("Backup and removal of Side business");
    await click("Put back");
    expect(shell.putBack).toHaveBeenCalledWith("local-1");
    await click("Delete the earlier books");
    expect(shell.forgetEarlier).not.toHaveBeenCalled();
    await click("Keep");
    await click("Delete the earlier books");
    await click("Delete");
    expect(shell.forgetEarlier).toHaveBeenCalledWith("local-1");
  });

  it("removes only once the name is typed, and offers a backup first", async () => {
    const { shell } = setup();
    await click("Backup and removal of Side business");
    await click("Remove workspace");
    expect(button("Remove").disabled).toBe(true);
    await click("Back up first");
    expect(shell.backup).toHaveBeenCalledWith("local-1", true);
    type("Type “Side business” to remove it", "side business");
    expect(button("Remove").disabled).toBe(true);
    fireEvent.submit(screen.getByRole("form", { name: "Remove workspace" }));
    expect(shell.removeBooks).not.toHaveBeenCalled();
    type("Type “Side business” to remove it", "Side business");
    await click("Remove");
    expect(shell.removeBooks).toHaveBeenCalledWith("local-1", "Side business");
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("Workspaces");
    expect(status()).toBe("Side business is removed.");
  });

  it("shows what is going on while it works, and holds everything else", async () => {
    let finish = (_: null) => undefined as void;
    const backup = vi.fn(() => new Promise<null>((resolve) => (finish = resolve)));
    const { rerender, shell } = setup({}, { backup });
    await click("Backup and removal of Corner shop");
    await click("Back up");
    rerender(<Workspaces view={base} shell={shell} step="files" />);
    expect(status()).toBe("Copying the documents…");
    for (const name of ["Back", "Back up", "Export", "Remove workspace"])
      expect(button(name).disabled, name).toBe(true);
    await act(async () => finish(null));
    expect(screen.queryByRole("status")).toBeNull();
  });
});

it("names a file for the day on this computer, not the day in London", () => {
  expect(today(new Date(2026, 0, 5, 23, 59))).toBe("2026-01-05");
});
