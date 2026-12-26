import { desktop } from "../lib/desktop";
import { useState } from "react";
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { financeV2Api, taxV2Api, type InboxState, type NeedItem } from "@finops/api-client";
import { PageHeader } from "@finops/ui";

import { accountingApi } from "../lib/accounting-api";
import { clearWorkspace, resolveActiveWorkspace } from "../lib/active-workspace";
import { copilotApi } from "../lib/copilot-api";
import * as preferences from "../lib/preferences";
import { navigate, usePathname } from "../lib/router";
import { AppShell } from "./AppShell";
import { PageBoundary } from "./ErrorBoundary";
import { useBackStep } from "./back-step";
import { useCopilotRecord, useHandToCopilot } from "./copilot-context";
import { PANEL_DEFAULT, PANEL_MIN, PANEL_STEP, panelMaxWidth } from "./copilot-dock";

const WIDTH_KEY = "lm.copilot-panel";

function setViewport(width: number) {
  Object.defineProperty(window, "innerWidth", { configurable: true, value: width });
  act(() => {
    window.dispatchEvent(new Event("resize"));
  });
}

function item(key: string, createdAt: string, extra: Partial<NeedItem> = {}): NeedItem {
  return {
    key,
    kind: "approval",
    id: key.split(":")[1] ?? key,
    title: "Approve a bill",
    detail: "Harbour Supplies",
    who: "Priya Nair",
    created_at: createdAt,
    expires_at: null,
    amount: "1250.0000",
    currency: "USD",
    readable: null,
    rule: null,
    waiting_reason: { code: "approval", words: "Waiting for you" },
    decide: { kind: "none", why: "" },
    open: { href_kind: "bill", id: "bill-9" },
    record: null,
    ...extra,
  };
}

const STATE: InboxState = {
  seen_through: "2026-11-20T08:00:00+00:00",
  unseen_count: 2,
  count: 3,
  newest: [
    item("approval:b", "2026-11-20T10:30:00.250000+00:00"),
    item("approval:a", "2026-11-20T09:00:00+00:00", {
      title: "Approve a payment",
      detail: null,
      amount: null,
      open: { href_kind: "payment_approval", id: null },
    }),
    item("approval:old", "2026-11-19T09:00:00+00:00", { title: "Approve an expense claim" }),
  ],
};

const clients: QueryClient[] = [];
function shell(width: number, path = "/app/tasks", page: React.ReactNode = <p>Page body</p>) {
  window.history.replaceState({}, "", path);
  setViewport(width);
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  clients.push(client);
  const tree = (body: React.ReactNode) => (
    <QueryClientProvider client={client}>
      <AppShell>{body}</AppShell>
    </QueryClientProvider>
  );
  const utils = render(tree(page));
  return { ...utils, show: (body: React.ReactNode) => utils.rerender(tree(body)) };
}

/** A record screen, which registers the record it shows. */
function RecordScreen({
  record,
}: {
  record: { kind: "invoice" | "party"; id: string; label: string } | null;
}) {
  useCopilotRecord(record);
  return <p>Record screen</p>;
}
const INVOICE = {
  kind: "invoice",
  id: "5b0d2d46-6a1c-4c4e-9f0e-1a2b3c4d5e6f",
  label: "INV-0007",
} as const;
const chip = () => screen.queryByRole("group", { name: "Record in context" });

/** Open the panel from the header and wait until it has handed focus to its composer. */
async function openDock(user: ReturnType<typeof userEvent.setup>) {
  await user.click(
    within(document.querySelector(".lm-contextbar") as HTMLElement).getByRole("button", {
      name: "Copilot",
    }),
  );
  const dock = await screen.findByRole("complementary", { name: "Copilot" });
  await waitFor(() =>
    expect(screen.getByRole("textbox", { name: "Message Copilot" })).toHaveFocus(),
  );
  return dock;
}

const header = () => document.querySelector(".lm-contextbar") as HTMLElement;
const copilotControl = () => within(header()).getByRole("button", { name: "Copilot" });

beforeEach(() => {
  localStorage.clear();
  clearWorkspace();
  vi.stubGlobal(
    "matchMedia",
    (query: string) =>
      ({
        matches: false,
        media: query,
        addEventListener: () => undefined,
        removeEventListener: () => undefined,
      }) as unknown as MediaQueryList,
  );
  resolveActiveWorkspace({
    tenant_mappings: [{ tenant_id: "tenant-a", label: "Alpha" }],
    active_tenant_context: "tenant-a",
  });
  vi.spyOn(accountingApi, "tenants").mockResolvedValue({
    tenant_mappings: [{ tenant_id: "tenant-a", label: "Alpha" }],
    active_tenant_context: "tenant-a",
  } as Awaited<ReturnType<typeof accountingApi.tenants>>);
  vi.spyOn(copilotApi, "conversationsPage").mockResolvedValue({
    conversations: [
      {
        id: "conversation-7",
        owner_user_id: "user-1",
        title: "Quarter close questions",
        status: "active",
        summary: null,
        archived_at: null,
        created_at: "2026-11-18T00:00:00+00:00",
        updated_at: "2026-11-18T00:00:00+00:00",
      },
    ],
    next_cursor: null,
  });
  vi.spyOn(copilotApi, "models").mockResolvedValue({ models: [], auto: null });
  vi.spyOn(copilotApi, "conversation").mockImplementation(async (id) => ({
    conversation: {
      id,
      owner_user_id: "user-1",
      title: "Quarter close questions",
      status: "active",
      summary: null,
      archived_at: null,
      created_at: "2026-11-18T00:00:00+00:00",
      updated_at: "2026-11-18T00:00:00+00:00",
    },
    messages: [],
  }));
  vi.spyOn(financeV2Api.reads, "inboxState").mockResolvedValue(STATE);
  vi.spyOn(taxV2Api, "profile").mockResolvedValue({ country: "IN" } as never);
  vi.spyOn(preferences, "getPreferences").mockResolvedValue({ country: "IN" } as never);
  vi.spyOn(preferences, "getDeniedOperations").mockResolvedValue(new Set());
  vi.spyOn(financeV2Api, "workflowInboxMarkSeen").mockResolvedValue({
    receipt: { result: { advanced: true } },
  } as unknown as Awaited<ReturnType<typeof financeV2Api.workflowInboxMarkSeen>>);
});

afterEach(() => {
  cleanup();
  clients.splice(0).forEach((client) => client.clear());
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  clearWorkspace();
});

describe("the shell header", () => {
  it("offers Copilot, notifications and search in that tab order, and no filled primary", async () => {
    const user = userEvent.setup();
    shell(1280);
    expect(screen.queryByRole("button", { name: /add document/i })).not.toBeInTheDocument();
    const buttons = Array.from(header().querySelectorAll<HTMLElement>('[data-slot="button"]'));
    expect(buttons.length).toBeGreaterThan(1);
    for (const control of buttons) {
      expect(control.classList.contains("bg-accent")).toBe(false);
    }
    // The workspace switcher comes first in the bar; from there the actions follow.
    await user.click(await screen.findByRole("button", { name: "Notifications, 2 new" }));
    await user.keyboard("{Escape}");
    copilotControl().focus();
    await user.tab();
    expect(screen.getByRole("button", { name: /^Notifications/ })).toHaveFocus();
    await user.tab();
    expect(screen.getByRole("button", { name: /Search pages and chats/ })).toHaveFocus();
  });

  it("shows the Copilot shortcut beside its label on a wide screen, not on a phone", () => {
    shell(1280);
    expect(copilotControl()).toHaveTextContent(/Copilot\s*Ctrl\+J/);
    expect(copilotControl()).toHaveAccessibleName("Copilot");
    cleanup();
    shell(390);
    const phone = within(header()).queryByRole("button", { name: "Copilot" });
    if (phone) expect(phone).not.toHaveTextContent(/Ctrl\+J/);
  });

  it("labels the first destination Home", () => {
    shell(1280);
    expect(screen.getByRole("link", { name: "Home" })).toHaveAttribute("href", "/app/home");
    expect(screen.queryByRole("link", { name: "Overview" })).not.toBeInTheDocument();
  });

  it("lists Copilot, Inbox with its count, the sections and Settings", async () => {
    shell(1280, "/app/home");
    const nav = screen.getByRole("navigation", { name: "Primary" });
    await within(nav).findByRole("link", { name: "GST" });
    await within(nav).findByRole("link", { name: /^Inbox\W+3 waiting$/ });
    expect(
      within(nav)
        .getAllByRole("link")
        .map((link) => link.getAttribute("href")),
    ).toEqual([
      "/app/ask",
      "/app/tasks",
      "/app/home",
      "/app/money/incoming",
      "/app/money/bills",
      "/app/money/bank",
      "/app/tools/items",
      "/app/tools/reports",
      "/app/tools/accounting",
      "/app/tools/tax",
      "/app/tools/contacts",
    ]);
    const side = screen.getByRole("complementary", { name: "Workspace sidebar" });
    expect(within(side).getByRole("link", { name: "Settings" })).toHaveAttribute(
      "href",
      "/app/settings",
    );
    expect(within(side).queryByText("Your chats")).not.toBeInTheDocument();
  });

  it("opens the current section's pages and marks the open one", () => {
    shell(1280, "/app/tools/purchases/po-1");
    const nav = screen.getByRole("navigation", { name: "Primary" });
    const pages = within(nav).getByRole("list", { name: "Purchases" });
    expect(within(pages).getByRole("link", { name: "Purchase orders" })).toHaveAttribute(
      "aria-current",
      "page",
    );
    expect(within(nav).getByRole("link", { name: "Purchases" })).toHaveAttribute(
      "aria-current",
      "true",
    );
    expect(within(nav).queryByRole("list", { name: "Sales" })).not.toBeInTheDocument();
  });

  it("offers + New beside the menu, and in the header when the sidebar is closed", async () => {
    const user = userEvent.setup();
    shell(1280, "/app/tools/tax");
    await user.click(screen.getByRole("button", { name: "New" }));
    await user.click(await screen.findByRole("menuitem", { name: "Invoice" }));
    expect(window.location.pathname).toBe("/app/money/invoices/new");
    await user.click(screen.getByRole("button", { name: "Collapse sidebar" }));
    expect(within(header()).getByRole("button", { name: "New" })).toBeVisible();
  });

  it("leaves Copilot and search to the tabs and drawer on a phone", () => {
    shell(375);
    expect(within(header()).queryByRole("button", { name: "Copilot" })).not.toBeInTheDocument();
    expect(
      within(header()).queryByRole("button", { name: /Search pages and chats/ }),
    ).not.toBeInTheDocument();
    const tabs = screen.getByRole("navigation", { name: "Primary mobile" });
    expect(within(tabs).getByRole("link", { name: "Copilot" })).toBeVisible();
  });

  it("offers a labelled Copilot control on a phone when it can carry the open record", async () => {
    shell(375, "/app/money/invoices/5b0d2d46", <RecordScreen record={INVOICE} />);
    const control = await within(header()).findByRole("button", { name: "Copilot" });
    expect(within(control).getByText("Copilot")).toHaveClass("lm-sr-only");
    expect(screen.queryByTestId("copilot-dock")).not.toBeInTheDocument();
  });

  it("lists every section in the phone's Menu, with each one's pages in reach", async () => {
    const user = userEvent.setup();
    shell(375);
    await user.click(screen.getByRole("button", { name: "Menu" }));
    const drawer = await screen.findByRole("dialog", { name: "LedgerMind" });
    const primary = within(drawer).getByRole("navigation", { name: "Primary" });
    for (const name of ["Sales", "Purchases", "Banking", "Items", "Reports", "Accounting"]) {
      expect(within(primary).getByRole("button", { name })).toHaveAttribute(
        "aria-expanded",
        "false",
      );
    }
    for (const name of ["Home", "GST"]) {
      expect(await within(primary).findByRole("link", { name })).toBeVisible();
    }
    expect(within(primary).getByRole("button", { name: "Contacts" })).toBeVisible();
    await user.click(within(primary).getByRole("button", { name: "Purchases" }));
    expect(within(primary).getByRole("link", { name: "Documents" })).toHaveAttribute(
      "href",
      "/app/money/evidence",
    );
    expect(within(drawer).getByRole("link", { name: "Settings" })).toBeVisible();
    expect(within(drawer).getByRole("button", { name: "Switch workspace" })).toBeVisible();
  });

  it("shows the open page's title and actions in the shared header", async () => {
    shell(
      1280,
      "/app/money",
      <PageHeader
        title="Money"
        subtitle="Where it stands"
        actions={<button type="button">New invoice</button>}
      />,
    );
    const title = await within(header()).findByRole("heading", { level: 1, name: "Money" });
    expect(screen.getAllByRole("heading", { level: 1 })).toEqual([title]);
    expect(within(header()).getByRole("button", { name: "New invoice" })).toBeVisible();
    // The line about the page stays with the page.
    expect(within(header()).queryByText("Where it stands")).not.toBeInTheDocument();
    expect(screen.getByText("Where it stands")).toBeVisible();
  });
});

describe("moving back", () => {
  it("adds Back on a phone screen outside the bottom bar, and returns", async () => {
    const user = userEvent.setup();
    shell(390, "/app/home");
    expect(within(header()).queryByRole("button", { name: "Back" })).not.toBeInTheDocument();
    act(() => navigate("/app/settings"));
    // The menu stays in the bottom bar, not in the header.
    expect(
      within(header()).queryByRole("button", { name: "Open sidebar" }),
    ).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Menu" })).toBeVisible();
    await user.click(within(header()).getByRole("button", { name: "Back" }));
    await waitFor(() => expect(window.location.pathname).toBe("/app/home"));
  });

  it("leaves a step inside a screen before it leaves the screen", async () => {
    const user = userEvent.setup();
    function Stepped() {
      const [open, setOpen] = useState(true);
      useBackStep(open ? () => setOpen(false) : null);
      return <p>{open ? "Inside the step" : "At the top"}</p>;
    }
    shell(1280, "/app/tools/tax", <Stepped />);
    await user.click(within(header()).getByRole("button", { name: "Back" }));
    expect(screen.getByText("At the top")).toBeInTheDocument();
    expect(window.location.pathname).toBe("/app/tools/tax");
    expect(within(header()).queryByRole("button", { name: "Back" })).not.toBeInTheDocument();
  });

  it("goes to the parent from a screen opened by its address", async () => {
    const user = userEvent.setup();
    shell(1280, "/app/money/bills/b1");
    await user.click(within(header()).getByRole("button", { name: "Back" }));
    expect(window.location.pathname).toBe("/app/money/bills");
  });
});

describe("the docked Copilot panel", () => {
  it("docks at 1280px, takes focus in its composer, and closes by its own control back to the header", async () => {
    const user = userEvent.setup();
    shell(1280);
    expect(screen.queryByTestId("copilot-dock")).not.toBeInTheDocument();
    expect(copilotControl()).toHaveAttribute("aria-pressed", "false");
    await user.click(copilotControl());
    const dock = await screen.findByRole("complementary", { name: "Copilot" });
    expect(copilotControl()).toHaveAttribute("aria-pressed", "true");
    expect(dock).toHaveStyle({ width: `${PANEL_DEFAULT}px` });
    expect(screen.getByText("Page body")).toBeInTheDocument();
    await waitFor(() =>
      expect(screen.getByRole("textbox", { name: "Message Copilot" })).toHaveFocus(),
    );
    // The panel is chrome plus the shared conversation: no page heading of its own.
    expect(within(dock).getByRole("button", { name: "New chat" })).toBeInTheDocument();
    expect(within(dock).getByRole("button", { name: "Chat history" })).toBeInTheDocument();
    await user.click(within(dock).getByRole("button", { name: "Close Copilot" }));
    expect(screen.queryByTestId("copilot-dock")).not.toBeInTheDocument();
    expect(copilotControl()).toHaveFocus();
  });

  it("closes on Escape from its header and returns focus to the Copilot control", async () => {
    const user = userEvent.setup();
    shell(1440);
    await user.click(copilotControl());
    const dock = await screen.findByRole("complementary", { name: "Copilot" });
    await waitFor(() =>
      expect(screen.getByRole("textbox", { name: "Message Copilot" })).toHaveFocus(),
    );
    // Escape inside the composer is the person's own: it does not close the panel.
    await user.keyboard("{Escape}");
    expect(screen.getByTestId("copilot-dock")).toBeInTheDocument();
    within(dock).getByRole("button", { name: "New chat" }).focus();
    await user.keyboard("{Escape}");
    expect(screen.queryByTestId("copilot-dock")).not.toBeInTheDocument();
    expect(copilotControl()).toHaveFocus();
  });

  it("lets a menu take Escape first: the history popover closes and the panel stays", async () => {
    const user = userEvent.setup();
    shell(1440);
    const dock = await openDock(user);
    const history = within(dock).getByRole("button", { name: "Chat history" });
    await user.click(history);
    expect(await screen.findByRole("dialog", { name: "Recent chats" })).toBeInTheDocument();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(screen.getByTestId("copilot-dock")).toBeInTheDocument();
    expect(history).toHaveFocus();
  });

  it("stays open across navigation and keeps the chosen thread", async () => {
    const user = userEvent.setup();
    shell(1280, "/app/tasks");
    const dock = await openDock(user);
    await user.click(within(dock).getByRole("button", { name: "Chat history" }));
    await user.click(await screen.findByRole("button", { name: "Quarter close questions" }));
    await waitFor(() =>
      expect(copilotApi.conversation).toHaveBeenCalledWith("conversation-7", expect.anything()),
    );
    act(() => navigate("/app/money"));
    act(() => navigate("/app/tools/accounting"));
    expect(screen.getByTestId("copilot-dock")).toBeInTheDocument();
    expect(copilotApi.conversation).toHaveBeenCalledTimes(1);
  });

  it("yields to the full-page Copilot, which is the same conversation surface", async () => {
    const user = userEvent.setup();
    shell(1280, "/app/tasks");
    await user.click(copilotControl());
    await screen.findByRole("complementary", { name: "Copilot" });
    act(() => navigate("/app/ask"));
    expect(screen.queryByTestId("copilot-dock")).not.toBeInTheDocument();
    act(() => navigate("/app/tasks"));
    expect(await screen.findByTestId("copilot-dock")).toBeInTheDocument();
  });

  it("takes focus only when a person opens it, not each time it comes back", async () => {
    const user = userEvent.setup();
    shell(1280, "/app/tasks");
    await openDock(user);
    act(() => navigate("/app/ask"));
    expect(screen.queryByTestId("copilot-dock")).not.toBeInTheDocument();
    const elsewhere = document.createElement("button");
    document.body.appendChild(elsewhere);
    elsewhere.focus();
    act(() => navigate("/app/tasks"));
    expect(await screen.findByTestId("copilot-dock")).toBeInTheDocument();
    await act(async () => {
      await new Promise((resolve) => window.requestAnimationFrame(() => resolve(undefined)));
    });
    expect(elsewhere).toHaveFocus();
    expect(screen.getByRole("textbox", { name: "Message Copilot" })).not.toHaveFocus();
    elsewhere.remove();
  });

  it("resizes by keyboard within 360px and the viewport's maximum, and remembers the width", async () => {
    const user = userEvent.setup();
    shell(1280);
    await openDock(user);
    const handle = await screen.findByRole("separator", { name: "Resize Copilot panel" });
    expect(handle).toHaveAttribute("aria-valuemin", String(PANEL_MIN));
    expect(handle).toHaveAttribute("aria-valuemax", String(panelMaxWidth(1280)));
    expect(handle).toHaveAttribute("aria-valuenow", String(PANEL_DEFAULT));
    handle.focus();
    await user.keyboard("{ArrowLeft}");
    expect(handle).toHaveAttribute("aria-valuenow", String(PANEL_DEFAULT + PANEL_STEP));
    await user.keyboard("{ArrowRight}{ArrowRight}");
    expect(handle).toHaveAttribute("aria-valuenow", String(PANEL_DEFAULT - PANEL_STEP));
    await user.keyboard("{End}");
    expect(handle).toHaveAttribute("aria-valuenow", String(panelMaxWidth(1280)));
    await user.keyboard("{ArrowLeft}");
    expect(handle).toHaveAttribute("aria-valuenow", String(panelMaxWidth(1280)));
    await user.keyboard("{Home}");
    expect(handle).toHaveAttribute("aria-valuenow", String(PANEL_MIN));
    await user.keyboard("{ArrowRight}");
    expect(handle).toHaveAttribute("aria-valuenow", String(PANEL_MIN));
    expect(JSON.parse(localStorage.getItem(WIDTH_KEY) ?? "{}")).toEqual({
      open: true,
      width: PANEL_MIN,
    });
    // Escape on the divider closes the panel too.
    await user.keyboard("{Escape}");
    expect(screen.queryByTestId("copilot-dock")).not.toBeInTheDocument();
    cleanup();
    shell(1280);
    await user.click(copilotControl());
    expect(await screen.findByRole("separator", { name: "Resize Copilot panel" })).toHaveAttribute(
      "aria-valuenow",
      String(PANEL_MIN),
    );
  });

  it("is open again on the next visit without taking focus when it was left open", async () => {
    localStorage.setItem(WIDTH_KEY, JSON.stringify({ open: true, width: 480 }));
    shell(1536);
    const dock = await screen.findByRole("complementary", { name: "Copilot" });
    expect(dock).toHaveStyle({ width: "480px" });
    expect(screen.getByRole("textbox", { name: "Message Copilot" })).not.toHaveFocus();
  });

  it("toggles with Ctrl+J and Command+J", async () => {
    const user = userEvent.setup();
    shell(1280);
    await user.keyboard("{Control>}j{/Control}");
    expect(await screen.findByTestId("copilot-dock")).toBeInTheDocument();
    await user.keyboard("{Meta>}j{/Meta}");
    expect(screen.queryByTestId("copilot-dock")).not.toBeInTheDocument();
  });

  it("falls back to the full page when the window narrows below 1280px", async () => {
    const user = userEvent.setup();
    shell(1280);
    await user.click(copilotControl());
    await screen.findByTestId("copilot-dock");
    setViewport(1100);
    expect(screen.queryByTestId("copilot-dock")).not.toBeInTheDocument();
    setViewport(1300);
    expect(await screen.findByTestId("copilot-dock")).toBeInTheDocument();
  });
});

describe("the record in context", () => {
  it("is the chip of the docked panel, through closing, reopening and moving around the screen", async () => {
    const user = userEvent.setup();
    shell(1280, "/app/money/invoices/5b0d2d46", <RecordScreen record={INVOICE} />);
    const dock = await openDock(user);
    expect(within(dock).getByRole("group", { name: "Record in context" })).toHaveTextContent(
      "INV-0007",
    );
    await user.click(within(dock).getByRole("button", { name: "Close Copilot" }));
    expect(chip()).not.toBeInTheDocument();
    await user.click(copilotControl());
    expect(await screen.findByRole("group", { name: "Record in context" })).toHaveTextContent(
      "INV-0007",
    );
    // Narrowing, widening and moving within the screen do not drop it either.
    setViewport(1500);
    act(() => navigate("/app/money/invoices/5b0d2d46?tab=lines"));
    expect(chip()).toHaveTextContent("INV-0007");
  });

  it("goes when the screen goes, and is replaced by the next record's", async () => {
    const user = userEvent.setup();
    const { show } = shell(1280, "/app/money", <RecordScreen record={INVOICE} />);
    await openDock(user);
    expect(chip()).toHaveTextContent("INV-0007");
    show(<RecordScreen record={{ kind: "party", id: "party-9", label: "Acme Traders" }} />);
    await waitFor(() => expect(chip()).toHaveTextContent("Acme Traders"));
    expect(chip()).not.toHaveTextContent("INV-0007");
    show(<p>Page body</p>);
    await waitFor(() => expect(chip()).not.toBeInTheDocument());
  });

  it("stays removed while the record stays open, and is offered again when it is reopened", async () => {
    const user = userEvent.setup();
    const { show } = shell(1280, "/app/money", <RecordScreen record={INVOICE} />);
    const dock = await openDock(user);
    await user.click(
      within(dock).getByRole("button", { name: "Remove INV-0007 from this message" }),
    );
    expect(chip()).not.toBeInTheDocument();
    await user.click(within(dock).getByRole("button", { name: "Close Copilot" }));
    await user.click(copilotControl());
    await screen.findByRole("complementary", { name: "Copilot" });
    expect(chip()).not.toBeInTheDocument();
    show(<p>Page body</p>);
    show(<RecordScreen record={INVOICE} />);
    await waitFor(() => expect(chip()).toHaveTextContent("INV-0007"));
  });

  it("shows no chip while the record is still loading", async () => {
    const user = userEvent.setup();
    shell(1280, "/app/money", <RecordScreen record={null} />);
    await openDock(user);
    expect(chip()).not.toBeInTheDocument();
  });

  it("travels in the address when Copilot opens as a page below 1280px", async () => {
    const user = userEvent.setup();
    shell(1024, "/app/money/invoices/5b0d2d46", <RecordScreen record={INVOICE} />);
    await user.click(copilotControl());
    expect(window.location.pathname).toBe("/app/ask");
    expect(new URLSearchParams(window.location.search).get("context")).toBe(
      `invoice:${INVOICE.id}`,
    );
    expect(new URLSearchParams(window.location.search).get("label")).toBe("INV-0007");
  });

  it("opens the plain page when no record is open", async () => {
    const user = userEvent.setup();
    shell(1024, "/app/money");
    await user.click(copilotControl());
    expect(window.location.pathname + window.location.search).toBe("/app/ask");
  });
});

/** A page with rows that hand things to Copilot: Correct, and an empty state. */
function HandOff() {
  const { ask, handDocument } = useHandToCopilot();
  return (
    <>
      <button
        type="button"
        onClick={() => ask({ kind: "ai_action", id: "ap-1", label: "Journal 1" })}
      >
        Correct it
      </button>
      <button type="button" onClick={handDocument}>
        Hand a document
      </button>
    </>
  );
}

describe("what a page hands to Copilot", () => {
  it("docks the panel with the change in its chip, and drops the chip when the page changes", async () => {
    const user = userEvent.setup();
    shell(1280, "/app/home", <HandOff />);
    expect(screen.queryByRole("complementary", { name: "Copilot" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Correct it" }));
    const dock = await screen.findByRole("complementary", { name: "Copilot" });
    expect(within(dock).getByRole("group", { name: "Record in context" })).toHaveTextContent(
      "Journal 1",
    );
    await waitFor(() =>
      expect(screen.getByRole("textbox", { name: "Message Copilot" })).toHaveFocus(),
    );
    // The panel stays across navigation; what the old page's row handed over does not.
    act(() => navigate("/app/money"));
    await waitFor(() => expect(chip()).not.toBeInTheDocument());
    expect(screen.getByRole("complementary", { name: "Copilot" })).toBeVisible();
  });

  it("brings the chip back when asked again after the person removed it", async () => {
    const user = userEvent.setup();
    shell(1280, "/app/home", <HandOff />);
    await user.click(screen.getByRole("button", { name: "Correct it" }));
    const dock = await screen.findByRole("complementary", { name: "Copilot" });
    await user.click(
      within(dock).getByRole("button", { name: "Remove Journal 1 from this message" }),
    );
    expect(chip()).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Correct it" }));
    expect(await screen.findByRole("group", { name: "Record in context" })).toHaveTextContent(
      "Journal 1",
    );
  });

  it("opens the full-page Copilot with the change in the address below 1280px", async () => {
    const user = userEvent.setup();
    shell(1024, "/app/home", <HandOff />);
    await user.click(screen.getByRole("button", { name: "Correct it" }));
    expect(window.location.pathname).toBe("/app/ask");
    const params = new URLSearchParams(window.location.search);
    expect(params.get("context")).toBe("ai_action:ap-1");
    expect(params.get("label")).toBe("Journal 1");
  });

  it("opens the docked composer's add menu to hand Copilot a document", async () => {
    const user = userEvent.setup();
    shell(1280, "/app/home", <HandOff />);
    await user.click(screen.getByRole("button", { name: "Hand a document" }));
    const menu = await screen.findByRole("menu", { name: "Add to message" });
    expect(within(menu).getByRole("menuitem", { name: "Add a document" })).toBeVisible();
    expect(within(menu).getByRole("menuitem", { name: "Review it myself" })).toBeVisible();
  });

  it("opens the add menu once, not again each time the composer comes back", async () => {
    const user = userEvent.setup();
    shell(1280, "/app/home", <HandOff />);
    await user.click(screen.getByRole("button", { name: "Hand a document" }));
    await screen.findByRole("menu", { name: "Add to message" });
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("menu")).not.toBeInTheDocument());
    const dock = await screen.findByRole("complementary", { name: "Copilot" });
    await user.click(within(dock).getByRole("button", { name: "Close Copilot" }));
    await user.click(copilotControl());
    await screen.findByRole("complementary", { name: "Copilot" });
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
  });

  it("opens the full-page Copilot below 1280px to hand over a document", async () => {
    const user = userEvent.setup();
    shell(1024, "/app/home", <HandOff />);
    await user.click(screen.getByRole("button", { name: "Hand a document" }));
    expect(window.location.pathname + window.location.search).toBe("/app/ask");
  });
});

describe("Copilot below 1280px and on its own page", () => {
  it("opens the full-page Copilot from the control, and back returns to the record", async () => {
    const user = userEvent.setup();
    shell(1024, "/app/money");
    await user.click(copilotControl());
    expect(window.location.pathname).toBe("/app/ask");
    expect(screen.queryByTestId("copilot-dock")).not.toBeInTheDocument();
    expect(copilotControl()).not.toHaveAttribute("aria-pressed");
    act(() => window.history.back());
    await waitFor(() => expect(window.location.pathname).toBe("/app/money"));
  });

  it("returns to the composer instead of opening a second panel on the Copilot page", async () => {
    const user = userEvent.setup();
    shell(1440, "/app/ask");
    expect(copilotControl()).not.toHaveAttribute("aria-pressed");
    document.body.focus();
    await user.click(copilotControl());
    expect(screen.queryByTestId("copilot-dock")).not.toBeInTheDocument();
  });
});

describe("shell dialogs", () => {
  it("opens search with Ctrl+K on the dialog primitive, focuses the field, and returns focus on Escape", async () => {
    const user = userEvent.setup();
    shell(1280);
    const opener = screen.getByRole("button", { name: /Search pages and chats \(Ctrl\+K\)/ });
    opener.focus();
    await user.click(opener);
    const dialog = await screen.findByRole("dialog", { name: "Search LedgerMind" });
    expect(
      within(dialog).getByRole("searchbox", { name: "Search pages, records and chats" }),
    ).toHaveFocus();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(opener).toHaveFocus();
  });

  it("finds a page by its name and opens it", async () => {
    const user = userEvent.setup();
    shell(1280);
    await user.keyboard("{Control>}k{/Control}");
    const dialog = await screen.findByRole("dialog", { name: "Search LedgerMind" });
    await user.type(within(dialog).getByRole("searchbox"), "journal");
    await user.click(within(dialog).getByRole("button", { name: "Journal entries" }));
    expect(window.location.pathname).toBe("/app/tools/journal");
  });

  it("lists workspaces in the switch dialog and closes it with Escape", async () => {
    const user = userEvent.setup();
    shell(1280);
    const opener = screen.getByRole("button", { name: "Switch workspace" });
    await user.click(opener);
    const dialog = await screen.findByRole("dialog", { name: "Switch workspace" });
    expect(await within(dialog).findByText("Current")).toBeInTheDocument();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(opener).toHaveFocus();
    expect(within(dialog).queryByRole("button", { name: "New workspace or server" })).toBeNull();
  });

  it("in the desktop app, offers its other workspaces and a way to add one", async () => {
    window.__LEDGERMIND_DESKTOP__ = {
      places: [
        { id: "this-computer", name: "This computer", server: false, current: true },
        { id: "local-1", name: "Side business", server: false, current: false },
        { id: "server-1", name: "app.example.com", server: true, current: false },
      ],
    };
    const assign = vi.fn();
    vi.spyOn(desktop, "follow").mockImplementation(assign);
    const user = userEvent.setup();
    shell(1280);
    await user.click(screen.getByRole("button", { name: "Switch workspace" }));
    const dialog = await screen.findByRole("dialog", { name: "Switch workspace" });
    expect(within(dialog).queryByRole("button", { name: /This computer$/ })).toBeNull();
    await user.click(within(dialog).getByRole("button", { name: /Side business/ }));
    expect(assign).toHaveBeenLastCalledWith("ledgermind://workspaces/switch/local-1");
    await user.click(screen.getByRole("button", { name: "Switch workspace" }));
    await user.click(await screen.findByRole("button", { name: "New workspace or server" }));
    expect(assign).toHaveBeenLastCalledWith("ledgermind://workspaces");
    delete window.__LEDGERMIND_DESKTOP__;
  });

  it("keeps New in the sidebar as a plus button", () => {
    shell(1280);
    const create = screen.getByRole("button", { name: "New" });
    expect(create.textContent).toBe("");
  });
});

describe("the browser tab's title", () => {
  it("names the page", () => {
    shell(1280, "/app/tools/journal");
    expect(document.title).toBe("Journal entries · LedgerMind");
  });

  it("names the section when the section is one screen", async () => {
    shell(1280, "/app/tasks");
    expect(document.title).toBe("Inbox · LedgerMind");
    cleanup();
    // The section's name for this workspace: tax is GST in India.
    shell(1280, "/app/tools/tax");
    await waitFor(() => expect(document.title).toBe("GST · LedgerMind"));
  });

  it("names the page a record sits under", () => {
    shell(1280, "/app/money/invoices/5b0d2d46-6a1c-4c4e-9f0e-1a2b3c4d5e6f");
    expect(document.title).toBe("Invoices · LedgerMind");
  });

  it("follows the screen, and is plain outside the shell", () => {
    const { unmount } = shell(1280, "/app/tools/journal");
    act(() => navigate("/app/money/bills"));
    expect(document.title).toBe("Bills · LedgerMind");
    act(() => navigate("/app/nowhere"));
    expect(document.title).toBe("LedgerMind");
    act(() => navigate("/app/home"));
    expect(document.title).toBe("Home · LedgerMind");
    unmount();
    expect(document.title).toBe("LedgerMind");
  });
});

describe("a page that fails to render", () => {
  function Journal(): React.JSX.Element {
    const path = usePathname();
    if (path === "/app/tools/journal") throw new Error("synthetic render failure");
    return <p>Page body at {path}</p>;
  }

  it("leaves the shell working: the error sits in the page area and the menu still navigates", async () => {
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    const user = userEvent.setup();
    shell(
      1280,
      "/app/tools/journal",
      <PageBoundary>
        <Journal />
      </PageBoundary>,
    );
    const main = screen.getByRole("main");
    expect(within(main).getByRole("alert")).toHaveTextContent("This page couldn’t be shown.");
    expect(within(header()).getByText("Journal entries")).toBeVisible();

    const menu = screen.getByRole("navigation", { name: "Primary" });
    await user.click(within(menu).getByRole("link", { name: /^Inbox/ }));
    expect(within(main).getByText("Page body at /app/tasks")).toBeVisible();
    expect(screen.queryByRole("alert")).toBeNull();
  });
});
