import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { financeV2Api, type InboxState, type NeedItem } from "@finops/api-client";

import { clearWorkspace, resolveActiveWorkspace } from "../lib/active-workspace";
import { NotificationsBell } from "./NotificationsBell";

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

const NEWEST = "2026-11-20T10:30:00.250000+00:00";
const STATE: InboxState = {
  seen_through: "2026-11-20T08:00:00+00:00",
  unseen_count: 2,
  count: 3,
  newest: [
    item("approval:b", NEWEST),
    item("approval:a", "2026-11-20T09:00:00+00:00", {
      title: "Approve a payment",
      detail: null,
      amount: null,
      open: { href_kind: "payment_approval", id: null },
    }),
    item("approval:old", "2026-11-19T09:00:00+00:00", { title: "Approve an expense claim" }),
  ],
};

let client: QueryClient;
function bell() {
  client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <NotificationsBell />
    </QueryClientProvider>,
  );
}
const markSeen = () => vi.mocked(financeV2Api.workflowInboxMarkSeen);
const inboxState = () => vi.mocked(financeV2Api.reads.inboxState);

beforeEach(() => {
  window.localStorage.clear();
  clearWorkspace();
  resolveActiveWorkspace({
    tenant_mappings: [{ tenant_id: "tenant-a", label: "Alpha" }],
    active_tenant_context: "tenant-a",
  });
  vi.spyOn(financeV2Api.reads, "inboxState").mockResolvedValue(STATE);
  vi.spyOn(financeV2Api, "workflowInboxMarkSeen").mockResolvedValue({
    receipt: { result: { advanced: true } },
  } as unknown as Awaited<ReturnType<typeof financeV2Api.workflowInboxMarkSeen>>);
});
afterEach(() => {
  cleanup();
  client.clear();
  vi.useRealTimers();
  vi.restoreAllMocks();
  clearWorkspace();
});

describe("the notifications control", () => {
  it("shows the number of new items as text and names it in the control's name", async () => {
    bell();
    const control = await screen.findByRole("button", { name: "Notifications, 2 new" });
    expect(control).toHaveTextContent("2");
  });

  it("shows no number and a plain name when nothing is new", async () => {
    inboxState().mockResolvedValue({ ...STATE, unseen_count: 0 });
    bell();
    const control = await screen.findByRole("button", { name: "Notifications" });
    expect(control).not.toHaveTextContent(/\d/);
  });

  it("lists the newest items on open, labels the new ones in words, and marks the newest seen", async () => {
    const user = userEvent.setup();
    bell();
    await user.click(await screen.findByRole("button", { name: "Notifications, 2 new" }));
    const list = await screen.findByRole("dialog", { name: "Needs you" });
    const rows = within(list).getAllByRole("listitem");
    expect(rows).toHaveLength(3);
    expect(within(rows[0]!).getByText("New")).toBeInTheDocument();
    expect(within(rows[1]!).getByText("New")).toBeInTheDocument();
    expect(within(rows[2]!).queryByText("New")).not.toBeInTheDocument();
    // The amount is the server's string with its currency code, never a parsed number.
    expect(within(rows[0]!).getByText("USD 1250.0000")).toBeInTheDocument();
    expect(within(rows[0]!).getByRole("link")).toHaveAttribute("href", "/app/money/bills/bill-9");
    expect(within(rows[1]!).getByRole("link")).toHaveAttribute("href", "/app/tasks");
    await waitFor(() => expect(markSeen()).toHaveBeenCalledOnce());
    expect(markSeen().mock.calls[0]?.[0]).toEqual({ seen_through: NEWEST });
  });

  it("keeps the New labels of the list being read after the cursor moves", async () => {
    const user = userEvent.setup();
    bell();
    await user.click(await screen.findByRole("button", { name: "Notifications, 2 new" }));
    await screen.findByRole("dialog", { name: "Needs you" });
    inboxState().mockResolvedValue({ ...STATE, seen_through: NEWEST, unseen_count: 0 });
    await waitFor(() => expect(markSeen()).toHaveBeenCalled());
    await waitFor(() => expect(inboxState()).toHaveBeenCalledTimes(2));
    expect(await screen.findAllByText("New")).toHaveLength(2);
  });

  it("does not move the cursor when nothing is new", async () => {
    const user = userEvent.setup();
    inboxState().mockResolvedValue({ ...STATE, seen_through: NEWEST, unseen_count: 0 });
    bell();
    await user.click(await screen.findByRole("button", { name: "Notifications" }));
    await screen.findByRole("dialog", { name: "Needs you" });
    expect(markSeen()).not.toHaveBeenCalled();
    expect(screen.queryByText("New")).not.toBeInTheDocument();
  });

  it("says so in one sentence with one action when nothing waits", async () => {
    const user = userEvent.setup();
    inboxState().mockResolvedValue({ seen_through: null, unseen_count: 0, count: 0, newest: [] });
    bell();
    await user.click(await screen.findByRole("button", { name: "Notifications" }));
    const list = await screen.findByRole("dialog", { name: "Needs you" });
    expect(within(list).getByText("Nothing is waiting for you.")).toBeInTheDocument();
    expect(within(list).getByRole("link", { name: "Open Tasks" })).toHaveAttribute(
      "href",
      "/app/tasks",
    );
    expect(markSeen()).not.toHaveBeenCalled();
  });

  it("shows a specific error with a way to try again", async () => {
    const user = userEvent.setup();
    inboxState().mockRejectedValueOnce(new Error("The notifications service is unavailable."));
    bell();
    await user.click(await screen.findByRole("button", { name: "Notifications" }));
    const list = await screen.findByRole("dialog", { name: "Needs you" });
    expect(await within(list).findByRole("alert")).toHaveTextContent(
      "The notifications service is unavailable.",
    );
    inboxState().mockResolvedValue({ ...STATE, unseen_count: 0 });
    await user.click(within(list).getByRole("button", { name: "Try again" }));
    expect(await within(list).findByText("Approve a payment")).toBeInTheDocument();
  });

  it("closes on Escape and returns focus to the control", async () => {
    const user = userEvent.setup();
    bell();
    const control = await screen.findByRole("button", { name: "Notifications, 2 new" });
    await user.click(control);
    await screen.findByRole("dialog", { name: "Needs you" });
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(control).toHaveFocus();
  });

  it("opens an item and closes the list", async () => {
    const user = userEvent.setup();
    bell();
    await user.click(await screen.findByRole("button", { name: "Notifications, 2 new" }));
    await user.click(await screen.findByRole("link", { name: /Approve a payment/ }));
    expect(window.location.pathname).toBe("/app/tasks");
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  });
});

describe("keeping the count current", () => {
  it("announces a change politely, but not the first load", async () => {
    bell();
    const live = screen.getByRole("status");
    expect(live).toHaveAttribute("aria-live", "polite");
    await screen.findByRole("button", { name: "Notifications, 2 new" });
    expect(live).toBeEmptyDOMElement();
    inboxState().mockResolvedValue({ ...STATE, unseen_count: 5 });
    await act(async () => {
      await client.invalidateQueries();
    });
    expect(await screen.findByRole("button", { name: "Notifications, 5 new" })).toBeInTheDocument();
    await waitFor(() => expect(live).toHaveTextContent("5 new notifications"));
  });

  it("refreshes when the window regains focus", async () => {
    bell();
    await screen.findByRole("button", { name: "Notifications, 2 new" });
    expect(inboxState()).toHaveBeenCalledTimes(1);
    inboxState().mockResolvedValue({ ...STATE, unseen_count: 3 });
    act(() => {
      window.dispatchEvent(new Event("visibilitychange"));
    });
    expect(await screen.findByRole("button", { name: "Notifications, 3 new" })).toBeInTheDocument();
    expect(inboxState()).toHaveBeenCalledTimes(2);
  });

  it("polls once a minute while the page is visible, and not while it is hidden", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    bell();
    await screen.findByRole("button", { name: "Notifications, 2 new" });
    expect(inboxState()).toHaveBeenCalledTimes(1);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(59_000);
    });
    expect(inboxState()).toHaveBeenCalledTimes(1);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2_000);
    });
    await waitFor(() => expect(inboxState()).toHaveBeenCalledTimes(2));
    const visibility = vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(180_000);
    });
    expect(inboxState()).toHaveBeenCalledTimes(2);
    visibility.mockRestore();
  });
});
