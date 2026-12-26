import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace } from "../../lib/active-workspace";
import {
  hoursFromNow,
  install,
  json,
  makeWorld,
  needItem,
  refused,
  type World,
} from "../home/surfaceWorld";
import { TasksPage } from "./TasksPage";

let client: QueryClient;
function renderTasks(): void {
  client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  render(
    <QueryClientProvider client={client}>
      <TasksPage />
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  window.history.replaceState({}, "", "/app/tasks");
});
afterEach(() => {
  cleanup();
  client?.clear();
  clearWorkspace();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

const REOPEN = "22222222-2222-4222-8222-222222222222";
const PAYMENT = "33333333-3333-4333-8333-333333333333";
const SUGGESTION = "44444444-4444-4444-8444-444444444444";
const CONVERSATION = "55555555-5555-4555-8555-555555555555";

const bill = (over: Partial<ReturnType<typeof needItem>> = {}) =>
  needItem({
    key: "approval:11111111",
    id: "11111111",
    title: "Approve a bill",
    detail: null,
    who: "Asha",
    amount: "250.0000",
    currency: "GBP",
    decide: {
      kind: "inline",
      approve: { via: "payables.bill.decide", id: "bill-1" },
      reject: { via: "payables.bill.decide", id: "bill-1" },
    },
    open: { href_kind: "bill", id: "bill-1" },
    ...over,
  });

const reopen = () =>
  needItem({
    key: `approval:${REOPEN}`,
    id: REOPEN,
    title: "Approve reopening a closed period",
    decide: {
      kind: "inline",
      approve: { via: "workflow.approval.decide", id: REOPEN },
      reject: { via: "workflow.approval.decide", id: REOPEN },
    },
  });

const journalSuggestion = (over: Partial<ReturnType<typeof needItem>> = {}) =>
  needItem({
    key: `suggestion:${SUGGESTION}`,
    kind: "suggestion",
    id: SUGGESTION,
    title: "Post a suggested journal entry",
    detail: "Office rent for November",
    who: "Copilot",
    amount: "1200.0000",
    currency: "EUR",
    waiting_reason: { code: "suggestion", words: "Copilot suggested this and is waiting for you" },
    decide: {
      kind: "inline",
      approve: { via: "copilot.suggestion.accept", id: SUGGESTION },
      reject: { via: "agent.suggestion.reject", id: SUGGESTION },
    },
    open: { href_kind: "journal", id: null },
    ...over,
  });

const pendingSuggestion = {
  id: SUGGESTION,
  suggestion_type: "JOURNAL_ENTRY",
  payload: {
    description: "Office rent for November",
    entry_date: "2026-11-01",
    lines: [
      { account_number: "6100", debit_amount: "1200.0000", credit_amount: "0.0000" },
      { account_number: "1000", debit_amount: "0.0000", credit_amount: "1200.0000" },
    ],
    aggregate_id: "agg-1",
  },
  proposed_amount: "1200.0000",
  status: "PENDING",
};

const heldJournal = () =>
  needItem({
    key: "approval:held-1",
    id: "held-1",
    title: "Review a change Copilot wants to make",
    detail: "Post a journal of 25.0000 USD dated 2026-06-15",
    who: "Copilot",
    amount: "25.0000",
    currency: "USD",
    readable: {
      version: 2,
      headline: "Post a journal of 25.0000 USD dated 2026-06-15",
      amount: "25.0000",
      currency: "USD",
      changes: [
        {
          subject: "1400 Tax receivable",
          field: "Balance (debits less credits)",
          before: "0.0000",
          after: "25.0000",
        },
      ],
      accounts: {
        kind: "touched",
        lines: [
          {
            number: "1400",
            name: "Tax receivable",
            debit: "25.0000",
            credit: "0.0000",
            tax_role: "TAX_RECEIVABLE",
          },
        ],
        total_debit: "25.0000",
        total_credit: "25.0000",
        more: null,
      },
      tax: { kind: "none", reason: "No tax is recorded on this journal." },
      lines: [],
      model_text: [{ label: "Description", text: "copilot gate journal" }],
      undo: "A person can undo it by posting a reversing journal.",
    },
    waiting_reason: {
      code: "policy_hold",
      words: "Held: every action waits for a person (Review everything)",
    },
    decide: {
      kind: "reject_only",
      why: "Approving here would not run it",
      reject: { via: "workflow.approval.decide", id: "held-1" },
      ask_copilot: { kind: "ai_action", id: "held-1" },
    },
  });

function run(world: World): void {
  install(world);
  renderTasks();
}

describe("Tasks: Needs you", () => {
  it("says who, what, when, how much and why it waits, with the record's own currency", async () => {
    run(
      makeWorld({
        needs: [bill(), journalSuggestion({ created_at: hoursFromNow(-72), expires_at: null })],
      }),
    );
    expect(await screen.findByRole("heading", { level: 1, name: "Inbox" })).toBeVisible();
    expect(await screen.findByText("Approve a bill")).toBeVisible();
    const row = within(screen.getByText("Approve a bill").closest("tr") as HTMLElement);
    expect(row.getByRole("cell", { name: "Asha" })).toBeVisible();
    expect(row.getByRole("cell", { name: "3 hours ago" })).toBeVisible();
    expect(row.getByRole("cell", { name: "in 20 hours" })).toBeVisible();
    expect(screen.getByText("£250.00")).toBeVisible();
    expect(screen.getByText("€1,200.00")).toBeVisible();
    const suggested = within(
      screen.getByText("Post a suggested journal entry").closest("tr") as HTMLElement,
    );
    expect(suggested.getByRole("cell", { name: "Copilot" })).toBeVisible();
    expect(suggested.getByRole("cell", { name: "3 days ago" })).toBeVisible();
    expect(screen.getAllByText("Waiting for your decision")).toHaveLength(1);
    expect(screen.getByText("Copilot suggested this and is waiting for you")).toBeVisible();
    // Each row carries its own record's currency and no other.
    expect(document.body.textContent).not.toMatch(/[₹$]/);
  });

  it("shows a held AI approval as its readable change and the rule, with the payload closed and no Approve", async () => {
    run(makeWorld({ needs: [heldJournal()] }));
    expect(await screen.findByText("Review a change Copilot wants to make")).toBeVisible();
    expect(
      screen.getByText("Held: every action waits for a person (Review everything)"),
    ).toBeVisible();
    expect(screen.getByRole("table", { name: "Accounts touched" })).toBeVisible();
    expect(screen.getByRole("table", { name: "Before and after" })).toBeVisible();
    expect(screen.getByText("Tax receivable account")).toBeVisible();
    expect(screen.getByText("“copilot gate journal”")).toBeVisible();
    expect(document.querySelector("pre")).toBeNull();
    expect(screen.getByText("Approving here would not run it")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Approve" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Reject" })).toBeEnabled();
  });

  it("rejects a held AI approval through the decide command and never sends an approval", async () => {
    const world = makeWorld({ needs: [heldJournal()] });
    run(world);
    await userEvent.click(await screen.findByRole("button", { name: "Reject" }));
    await waitFor(() =>
      expect(screen.queryByText("Review a change Copilot wants to make")).not.toBeInTheDocument(),
    );
    expect(world.calls).toHaveLength(1);
    expect(world.calls[0]?.path).toMatch(/\/commands\/workflow\.approval\.decide$/);
    expect(world.calls[0]?.body).toMatchObject({
      payload: { approval_id: "held-1", decision: "REJECT" },
    });
  });

  it("hands a held AI approval to Copilot with the change as context", async () => {
    run(makeWorld({ needs: [heldJournal()] }));
    await userEvent.click(await screen.findByRole("button", { name: "Ask Copilot to do it" }));
    // Outside the shell the full-page Copilot opens, with the change in the address.
    expect(window.location.pathname).toBe("/app/ask");
    const params = new URLSearchParams(window.location.search);
    expect(params.get("context")).toBe("ai_action:held-1");
    expect(params.get("label")).toBe("Post a journal of 25.0000 USD dated 2026-06-15");
  });

  it("offers no buttons on a request the person made under a separation-of-duties rule", async () => {
    run(
      makeWorld({
        needs: [
          needItem({
            decide: { kind: "none", why: "Another person must decide this" },
            who: "You",
          }),
        ],
      }),
    );
    expect(await screen.findByText("Another person must decide this")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Approve" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Reject" })).not.toBeInTheDocument();
  });

  it("approves a bill through the bill's command, removes the row and leaves the others alone", async () => {
    const world = makeWorld({ needs: [bill(), reopen()] });
    run(world);
    const row = (await screen.findByText("Approve a bill")).closest("tr") as HTMLElement;
    await userEvent.click(within(row).getByRole("button", { name: "Approve" }));

    await waitFor(() => expect(screen.queryByText("Approve a bill")).not.toBeInTheDocument());
    expect(screen.getByText("Approve reopening a closed period")).toBeVisible();
    const call = world.calls.find((c) => c.path.endsWith("/commands/payables.bill.decide"));
    expect(call?.body).toMatchObject({ payload: { bill_id: "bill-1", decision: "APPROVE" } });
  });

  it("rejects through the generic approval command and then shows the empty state", async () => {
    const world = makeWorld({ needs: [reopen()] });
    run(world);
    await userEvent.click(await screen.findByRole("button", { name: "Reject" }));
    await waitFor(() =>
      expect(screen.queryByText("Approve reopening a closed period")).not.toBeInTheDocument(),
    );
    const call = world.calls.find((c) => c.path.endsWith("/commands/workflow.approval.decide"));
    expect(call?.body).toMatchObject({ payload: { approval_id: REOPEN, decision: "REJECT" } });
    expect(await screen.findByText("Nothing waiting.")).toBeVisible();
  });

  it("rejects many at once through each row's own path, and leaves a suggestion's accept to its row", async () => {
    const world = makeWorld({
      needs: [bill(), reopen(), journalSuggestion(), heldJournal()],
      commands: { "workflow.approval.decide": () => refused("FORBIDDEN") },
    });
    run(world);
    await userEvent.click(await screen.findByRole("checkbox", { name: "Select all needs you" }));
    // Accepting a suggestion posts a journal nobody has looked at, and a held
    // approval has no approve: neither is part of Approve.
    expect(screen.getByRole("button", { name: "Approve 2" })).toBeVisible();
    await userEvent.click(screen.getByRole("button", { name: "Reject 4" }));
    await userEvent.click(
      within(screen.getByRole("dialog", { name: "Reject 4 items?" })).getByRole("button", {
        name: "Reject",
      }),
    );
    const dialog = await screen.findByRole("dialog", { name: "2 items rejected, 2 not" });
    const failures = within(dialog).getAllByRole("listitem");
    expect(failures.map((item) => item.firstElementChild?.textContent)).toEqual([
      "Approve reopening a closed period",
      "Review a change Copilot wants to make: Post a journal of 25.0000 USD dated 2026-06-15",
    ]);
    expect(failures[0]).not.toHaveTextContent("FORBIDDEN");
    expect(world.calls.map((call) => call.path.split("/").at(-1))).toEqual([
      "payables.bill.decide",
      "workflow.approval.decide",
      "agent.suggestion.reject",
      "workflow.approval.decide",
    ]);
  });

  it("shows a denied approval in words and keeps the row", async () => {
    run(
      makeWorld({
        needs: [reopen()],
        commands: { "workflow.approval.decide": () => refused("FORBIDDEN") },
      }),
    );
    await userEvent.click(await screen.findByRole("button", { name: "Approve" }));

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent(/You don’t have permission to decide this/);
    expect(alert).not.toHaveTextContent("FORBIDDEN");
    expect(screen.getByText("Approve reopening a closed period")).toBeVisible();
    expect(screen.getByRole("button", { name: "Approve" })).toBeEnabled();
  });

  it("sends a payment approval to its own page instead of deciding the bare approval", async () => {
    run(
      makeWorld({
        needs: [
          needItem({
            key: `approval:${REOPEN}`,
            id: REOPEN,
            title: "Approve a payment",
            amount: "90.0000",
            currency: "USD",
            decide: { kind: "open_record", href_kind: "payment_approval", id: PAYMENT },
            open: { href_kind: "payment_approval", id: PAYMENT },
          }),
        ],
      }),
    );
    expect(await screen.findByText("Approve a payment")).toBeVisible();
    expect(screen.getByText("$90.00")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Approve" })).not.toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Review" })).toHaveAttribute(
      "href",
      `/app/money/payments/approve?intent=${PAYMENT}&approval=${REOPEN}`,
    );
  });

  it("links a bill approval to the bill itself", async () => {
    run(makeWorld({ needs: [bill()] }));
    expect(await screen.findByRole("link", { name: "Open" })).toHaveAttribute(
      "href",
      "/app/money/bills/bill-1",
    );
  });

  it("links an automatic task that needs a person to its conversation", async () => {
    run(
      makeWorld({
        needs: [
          needItem({
            key: "trigger:run-1",
            kind: "trigger_run",
            id: "run-1",
            title: "An automatic AI task failed",
            detail: "The model could not be reached.",
            who: "Copilot, automatically (a document you added)",
            waiting_reason: { code: "failed", words: "The model could not be reached." },
            decide: { kind: "open_record", href_kind: "conversation", id: CONVERSATION },
            open: { href_kind: "conversation", id: CONVERSATION },
          }),
        ],
      }),
    );
    expect(await screen.findByText("An automatic AI task failed")).toBeVisible();
    expect(screen.getByRole("link", { name: "Review" })).toHaveAttribute(
      "href",
      `/app/ask?conversation=${CONVERSATION}`,
    );
    expect(screen.queryByRole("button", { name: "Approve" })).not.toBeInTheDocument();
  });

  it("approves and rejects Copilot's own proposal through its route", async () => {
    const proposal = (id: string) =>
      needItem({
        key: `proposal:${id}`,
        kind: "chat_proposal",
        id,
        title: "Review what Copilot proposed",
        who: "Copilot in your chat",
        decide: {
          kind: "inline",
          approve: { via: "copilot.proposal.approve", id },
          reject: { via: "copilot.proposal.reject", id },
        },
      });
    const world = makeWorld({
      needs: [proposal("p1"), proposal("p2")],
      http: {
        "POST /api/v1/copilot/proposals/p1/approve": () => json({ run_id: "r1" }),
        "POST /api/v1/copilot/proposals/p2/reject": () => json({ run_id: "r2" }),
      },
    });
    run(world);
    const rows = await screen.findAllByTestId("list-row");
    await userEvent.click(within(rows[0] as HTMLElement).getByRole("button", { name: "Approve" }));
    await waitFor(() => expect(screen.getAllByTestId("list-row")).toHaveLength(1));
    await userEvent.click(screen.getByRole("button", { name: "Reject" }));
    await waitFor(() => expect(screen.queryByTestId("list-row")).not.toBeInTheDocument());
    expect(world.calls.map((c) => c.path)).toEqual([
      "/api/v1/copilot/proposals/p1/approve",
      "/api/v1/copilot/proposals/p2/reject",
    ]);
  });

  it("shows what will happen before accepting a suggestion, and only then posts", async () => {
    const world = makeWorld({
      needs: [journalSuggestion()],
      suggestions: [pendingSuggestion],
      http: {
        [`POST /api/v1/copilot/suggestions/${SUGGESTION}/accept`]: () =>
          json({ submitted: true, authorization_denied: false, status: { success: true } }),
      },
    });
    run(world);
    await userEvent.click(await screen.findByRole("button", { name: "Accept" }));

    const dialog = await screen.findByRole("dialog", { name: "Accept this suggestion?" });
    expect(within(dialog).getByText("Office rent for November")).toBeVisible();
    await waitFor(() => expect(within(dialog).getByText("2026-11-01")).toBeVisible());
    expect(within(dialog).getByText(/Account number 6100/)).toBeVisible();
    expect(within(dialog).getByText("€1,200.00")).toBeVisible();
    expect(within(dialog).queryByText(/agg-1/)).not.toBeInTheDocument();
    expect(world.calls.filter((c) => c.path.includes("/accept"))).toHaveLength(0);

    await userEvent.click(within(dialog).getByRole("button", { name: "Accept" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(world.calls.filter((c) => c.path.includes("/accept"))).toHaveLength(1);
    await waitFor(() =>
      expect(screen.queryByText("Post a suggested journal entry")).not.toBeInTheDocument(),
    );
  });

  it("keeps the row and shows an inline error when accepting is denied", async () => {
    run(
      makeWorld({
        needs: [journalSuggestion()],
        suggestions: [pendingSuggestion],
        http: {
          [`POST /api/v1/copilot/suggestions/${SUGGESTION}/accept`]: () =>
            json({ submitted: false, authorization_denied: true, status: null }),
        },
      }),
    );
    await userEvent.click(await screen.findByRole("button", { name: "Accept" }));
    const dialog = await screen.findByRole("dialog");
    await userEvent.click(within(dialog).getByRole("button", { name: "Accept" }));

    expect(await within(dialog).findByRole("alert")).toHaveTextContent(/don’t have permission/);
    await userEvent.click(within(dialog).getByRole("button", { name: "Not now" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(screen.getByText("Post a suggested journal entry")).toBeVisible();
  });

  it("keeps the dialog open with an inline error when accepting fails on the server", async () => {
    run(
      makeWorld({
        needs: [journalSuggestion()],
        suggestions: [pendingSuggestion],
        http: {
          [`POST /api/v1/copilot/suggestions/${SUGGESTION}/accept`]: () =>
            json({ error: "Period is closed" }, 400),
        },
      }),
    );
    await userEvent.click(await screen.findByRole("button", { name: "Accept" }));
    const dialog = await screen.findByRole("dialog");
    await userEvent.click(within(dialog).getByRole("button", { name: "Accept" }));
    expect(await within(dialog).findByRole("alert")).toBeVisible();
    expect(screen.getByRole("dialog")).toBeVisible();
  });

  it("rejects a suggestion for good through the person-only command", async () => {
    const world = makeWorld({ needs: [journalSuggestion()] });
    run(world);
    expect(screen.queryByRole("button", { name: "Not now" })).not.toBeInTheDocument();
    await userEvent.click(await screen.findByRole("button", { name: "Reject" }));
    await waitFor(() =>
      expect(screen.queryByText("Post a suggested journal entry")).not.toBeInTheDocument(),
    );
    expect(world.calls).toHaveLength(1);
    expect(world.calls[0]?.path).toMatch(/\/commands\/agent\.suggestion\.reject$/);
    expect(world.calls[0]?.body).toMatchObject({ payload: { suggestion_id: SUGGESTION } });
  });

  it("offers a suggestion the server will not let a person accept only Reject and a link", async () => {
    run(
      makeWorld({
        needs: [
          needItem({
            key: "suggestion:cat-1",
            kind: "suggestion",
            id: "cat-1",
            title: "Review a suggested category",
            detail: "Likely software",
            decide: {
              kind: "reject_only",
              why: "Review it on its own page. You can dismiss it here",
              reject: { via: "agent.suggestion.reject", id: "cat-1" },
              ask_copilot: null,
            },
          }),
        ],
      }),
    );
    expect(await screen.findByText("Review a suggested category")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Accept" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Ask Copilot to do it" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Reject" })).toBeEnabled();
  });

  it("shows one sentence and one action when nothing is waiting, and the action hands Copilot a document", async () => {
    run(makeWorld());
    expect(await screen.findByText("Nothing waiting.")).toBeVisible();
    await userEvent.click(screen.getByRole("button", { name: "Hand Copilot a document" }));
    expect(window.location.pathname).toBe("/app/ask");
  });

  it("shows a loading state, then an inline error with a retry", async () => {
    const world = makeWorld({ needs: [reopen()], fail: new Set(["needs"]) });
    run(world);
    expect(screen.getByRole("status", { name: "Loading what needs you" })).toBeVisible();
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent(/Couldn’t load what needs you/);
    world.fail.clear();
    await userEvent.click(within(alert).getByRole("button", { name: "Try again" }));
    expect(await screen.findByText("Approve reopening a closed period")).toBeVisible();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("pages through everything that waits, and says when a later page could not load", async () => {
    const needs = Array.from({ length: 5 }, (_, i) =>
      needItem({
        key: `approval:n${i}`,
        id: `n${i}`,
        title: `Request ${i}`,
        decide: { kind: "none", why: "Open the record to decide this" },
      }),
    );
    const world = makeWorld({ needs, pageSize: 2, fail: new Set(["needs_next"]) });
    run(world);
    expect(await screen.findByText("Request 0")).toBeVisible();
    expect(screen.getByText("Request 1")).toBeVisible();
    expect(screen.queryByText("Request 2")).not.toBeInTheDocument();

    await userEvent.click(screen.getByRole("button", { name: "Show more" }));
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Some rows couldn’t load. The ones that did are shown.");
    expect(screen.getByText("Request 1")).toBeVisible();

    world.fail.clear();
    await userEvent.click(within(alert).getByRole("button", { name: "Try again" }));
    expect(await screen.findByText("Request 3")).toBeVisible();
    await userEvent.click(screen.getByRole("button", { name: "Show more" }));
    expect(await screen.findByText("Request 4")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Show more" })).not.toBeInTheDocument();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });
});
