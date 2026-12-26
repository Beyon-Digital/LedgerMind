import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";
import { Select } from "@finops/ui/primitives";

import { clearWorkspace, resolveActiveWorkspace } from "../lib/active-workspace";
import { AppShell } from "./AppShell";
import { CLIENTS, SECTIONS } from "./nav";
import { shortcutGroups } from "./shortcuts";

const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });
const MAPPINGS = [
  { tenant_id: "t1", name: "Acme" },
  { tenant_id: "t2", name: "Birch" },
];

beforeEach(() => {
  localStorage.clear();
  window.history.replaceState({}, "", "/app/settings");
  resolveActiveWorkspace({ tenant_mappings: MAPPINGS });
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "test",
    getTenantId: () => "t1",
    fetchImpl: vi.fn(async (input: RequestInfo | URL) =>
      new URL(String(input)).pathname === "/auth/tenants"
        ? json({ tenant_mappings: MAPPINGS })
        : json({ error: { code: "NOT_FOUND", message: "none" } }, 404),
    ) as typeof fetch,
  });
});
afterEach(() => {
  cleanup();
  clearWorkspace();
  resetClientEnvironment();
  vi.useRealTimers();
});

function show(page: React.ReactNode = <p>Page body</p>) {
  render(
    <QueryClientProvider
      client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
    >
      <AppShell>{page}</AppShell>
    </QueryClientProvider>,
  );
  return userEvent.setup();
}
const at = () => window.location.pathname;

describe("keyboard shortcuts", () => {
  it("gives every section its own key, and no two shortcuts the same", () => {
    const nothing = () => undefined;
    const keys = shortcutGroups({
      sections: [CLIENTS, ...SECTIONS],
      go: nothing,
      search: nothing,
      switchWorkspace: nothing,
      help: nothing,
    }).flatMap((group) => group.shortcuts.map((shortcut) => shortcut.keys.join(" ")));
    expect(new Set(keys).size).toBe(keys.length);
    // No shortcut starts another, or the longer one could never be reached.
    for (const key of keys) expect(keys.filter((other) => other.startsWith(`${key} `))).toEqual([]);
  });

  it("goes to a section, and starts an invoice or a bill", async () => {
    const user = show();
    await user.keyboard("gs");
    expect(at()).toBe("/app/money/incoming");
    await user.keyboard("gb");
    expect(at()).toBe("/app/money/bank");
    await user.keyboard("ni");
    expect(at()).toBe("/app/money/invoices/new");
    await user.keyboard("nb");
    expect(at()).toBe("/app/money/bills/new");
    // A key that does not follow starts again: "x", then "g h".
    await user.keyboard("xgh");
    expect(at()).toBe("/app/home");
  });

  it("forgets the first key after a pause", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
    show();
    await user.keyboard("g");
    act(() => void vi.advanceTimersByTime(2000));
    await user.keyboard("s");
    expect(at()).toBe("/app/settings");
  });

  it("opens search with / and the workspaces with g w", async () => {
    const user = show();
    await user.keyboard("/");
    const field = within(screen.getByRole("dialog", { name: "Search LedgerMind" })).getByRole(
      "searchbox",
    );
    await waitFor(() => expect(field).toHaveFocus());
    // The key that opened it is not typed into it.
    expect(field).toHaveValue("");
    await user.keyboard("{Escape}");
    await user.keyboard("gw");
    expect(await screen.findByRole("dialog", { name: "Switch workspace" })).toBeVisible();
    expect(await screen.findByRole("button", { name: /Birch/ })).toBeVisible();
  });

  it("never answers while a person types, picks from a list, holds a modifier or has a dialog open", async () => {
    const user = show(
      <>
        <input aria-label="Memo" />
        <textarea aria-label="Note" />
        <div contentEditable suppressContentEditableWarning aria-label="Rich" tabIndex={0} />
        <Select
          aria-label="Status"
          value="a"
          onValueChange={() => undefined}
          options={[
            { value: "a", label: "Asia" },
            { value: "g", label: "Greece" },
          ]}
        />
      </>,
    );
    for (const label of ["Memo", "Note", "Rich"]) {
      await user.click(screen.getByLabelText(label));
      await user.keyboard("gs?/");
    }
    expect(screen.getByLabelText("Memo")).toHaveValue("gs?/");
    screen.getByRole("combobox", { name: "Status" }).focus();
    await user.keyboard("gs");
    expect(at()).toBe("/app/settings");
    expect(screen.queryByRole("dialog")).toBeNull();

    act(() => (document.activeElement as HTMLElement).blur());
    await user.keyboard("{Control>}g{/Control}s");
    expect(at()).toBe("/app/settings");

    await user.keyboard("?");
    expect(screen.getByRole("dialog", { name: "Keyboard shortcuts" })).toBeVisible();
    await user.keyboard("gs");
    expect(at()).toBe("/app/settings");
  });

  it("lists them all behind ?, and can be turned off and found again through search", async () => {
    const user = show();
    await user.keyboard("?");
    const sheet = within(screen.getByRole("dialog", { name: "Keyboard shortcuts" }));
    const goTo = within(sheet.getByRole("region", { name: "Go to" }));
    expect(goTo.getByText("Sales").closest("div")).toHaveTextContent("SalesGthenS");
    // Not in a firm: the menu has no Clients, so neither has this.
    expect(goTo.queryByText("Clients")).toBeNull();
    expect(sheet.getByRole("region", { name: "Create" })).toHaveTextContent("New invoice");

    const toggle = sheet.getByRole("switch", { name: "Use shortcuts" });
    expect(toggle).toBeChecked();
    await user.click(toggle);
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await user.keyboard("gs?");
    expect(at()).toBe("/app/settings");
    expect(screen.queryByRole("dialog")).toBeNull();

    await user.keyboard("{Control>}k{/Control}");
    await user.type(await screen.findByRole("searchbox"), "shortcuts");
    await user.click(screen.getByRole("button", { name: /Keyboard shortcuts/ }));
    await user.click(await screen.findByRole("switch", { name: "Use shortcuts" }));
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await user.keyboard("gs");
    expect(at()).toBe("/app/money/incoming");
  });
});
