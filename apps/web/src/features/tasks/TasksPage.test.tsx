import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace } from "../../lib/active-workspace";
import { resetHiddenDecisions } from "./decisions";
import { TasksPage } from "./TasksPage";

const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });

const BILL = "11111111-1111-4111-8111-111111111111";
const REOPEN = "22222222-2222-4222-8222-222222222222";
const PAYMENT = "33333333-3333-4333-8333-333333333333";
const SUGGESTION = "44444444-4444-4444-8444-444444444444";

const hoursFromNow = (h: number) => new Date(Date.now() + h * 3_600_000).toISOString();

function approval(over: Record<string, unknown>) {
  return {
    approval_id: "a",
    operation: "close.period.reopen",
    bound_digest: "d",
    source_kind: null,
    source_id: null,
    amount: null,
    currency: null,
    beneficiary_id: null,
    beneficiary_revision: null,
    approver_spec: {},
    expires_at: hoursFromNow(20),
    impact_preview: {},
    requester: { kind: "USER", id: "u", membership_id: "m-asha" },
    state: "REQUESTED",
    decided_at: null,
    decision_reason: null,
    row_version: 1,
    ...over,
  };
}

interface Server {
  approvals: Array<Record<string, unknown>>;
  suggestions: Array<Record<string, unknown>>;
  baseCurrency: string;
  decide: (operation: string, body: Record<string, unknown>) => Response;
  accept: (id: string) => Response;
  failLists: boolean;
  calls: Array<{ path: string; body: unknown }>;
}

const ok = (result: Record<string, unknown> = {}) =>
  json({ receipt: { state: "SUCCEEDED", result }, effects: [] });
const denied = () =>
  json({ receipt: { state: "DENIED", error_code: "FORBIDDEN", error_reason: null }, effects: [] });

function makeServer(over: Partial<Server> = {}): Server {
  return {
    approvals: [],
    suggestions: [],
    baseCurrency: "EUR",
    decide: () => ok({ state: "APPROVED" }),
    accept: () => json({ submitted: true, authorization_denied: false, status: { success: true } }),
    failLists: false,
    calls: [],
    ...over,
  };
}

function install(server: Server): void {
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "test",
    getTenantId: () => "tenant-x",
    fetchImpl: vi.fn(async (input, init = {}) => {
      const path = new URL(String(input)).pathname;
      const method = init.method ?? "GET";
      const body = typeof init.body === "string" ? JSON.parse(init.body) : undefined;
      if (method === "POST") server.calls.push({ path, body });
      if (path === "/api/v1/preferences")
        return json({
          base_currency: server.baseCurrency,
          country: "IN",
          fiscal_year_start_month: 4,
          business_type: "x",
          version: 1,
          updated_at: "2026-01-01T00:00:00+00:00",
        });
      if (path === "/api/v2/finance/identity/members")
        return json({
          ok: true,
          data: {
            items: [
              {
                membership_id: "m-asha",
                user_id: "u",
                role: "OWNER",
                granted_scopes: [],
                version: 1,
                label: "Asha",
                is_you: false,
                created_at: "2026-01-01T00:00:00+00:00",
              },
            ],
          },
        });
      if (path.endsWith("/reads/workflow/list_approvals")) {
        if (server.failLists) return json({ error: "down" }, 500);
        return json({ ok: true, data: { items: server.approvals, next_cursor: null } });
      }
      if (path === "/api/v1/copilot/suggestions/pending") {
        if (server.failLists) return json({ error: "down" }, 500);
        return json(server.suggestions);
      }
      const command = path.match(/\/commands\/([^/]+)$/);
      if (command && command[1]) {
        const response = server.decide(command[1], body?.payload ?? {});
        const parsed = (await response.clone().json()) as { receipt?: { state?: string } };
        if (parsed.receipt?.state === "SUCCEEDED") {
          // A decided approval leaves the REQUESTED list on the server.
          const payload = (body?.payload ?? {}) as Record<string, string>;
          server.approvals = server.approvals.filter(
            (a) =>
              a["approval_id"] !== payload["approval_id"] && a["source_id"] !== payload["bill_id"],
          );
        }
        return response;
      }
      const accept = path.match(/^\/api\/v1\/copilot\/suggestions\/([^/]+)\/accept$/);
      if (accept && accept[1]) {
        const response = server.accept(accept[1]);
        if (response.status === 200) {
          const parsed = (await response.clone().json()) as { submitted?: boolean };
          if (parsed.submitted)
            server.suggestions = server.suggestions.filter((s) => s["id"] !== accept[1]);
        }
        return response;
      }
      return json({ ok: true, data: null });
    }) as typeof fetch,
  });
}

let client: QueryClient;
function renderTasks(): void {
  client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  render(
    <QueryClientProvider client={client}>
      <TasksPage />
    </QueryClientProvider>,
  );
}

const journalSuggestion = {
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
  created_at: new Date(Date.now() - 3 * 86_400_000).toISOString(),
};

beforeEach(() => {
  resetHiddenDecisions();
});
afterEach(() => {
  cleanup();
  client?.clear();
  clearWorkspace();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

const bill = (over: Record<string, unknown> = {}) =>
  approval({
    approval_id: BILL,
    operation: "payables.bill.post",
    source_kind: "ap_bills",
    source_id: "bill-1",
    amount: "250.0000",
    ...over,
  });

describe("Tasks decisions", () => {
  it("says who, what and when, and shows amounts in the workspace base currency", async () => {
    const server = makeServer({
      baseCurrency: "GBP",
      approvals: [bill()],
      suggestions: [journalSuggestion],
    });
    install(server);
    renderTasks();

    expect(await screen.findByText("Approve a bill")).toBeVisible();
    await waitFor(() => expect(screen.getByText(/Requested by Asha/)).toBeVisible());
    expect(screen.getByText(/Expires/)).toBeVisible();
    expect(screen.getByText("Post a suggested journal entry")).toBeVisible();
    expect(screen.getByText(/Suggested 3 days ago/)).toBeVisible();
    await waitFor(() => expect(screen.getByText("GBP 250.0000")).toBeVisible());
    expect(screen.getByText("GBP 1200.0000")).toBeVisible();
    expect(document.body.textContent).not.toContain("₹");
  });

  it("takes the currency from preferences, not a fixed symbol", async () => {
    const server = makeServer({ baseCurrency: "JPY", suggestions: [journalSuggestion] });
    install(server);
    renderTasks();
    await waitFor(() => expect(screen.getByText("JPY 1200.0000")).toBeVisible());
    expect(document.body.textContent).not.toMatch(/[₹$€£]/);
  });

  it("approves a bill, removes the row and leaves the other rows alone", async () => {
    const server = makeServer({ approvals: [bill(), approval({ approval_id: REOPEN })] });
    install(server);
    renderTasks();
    const row = (await screen.findByText("Approve a bill")).closest("li") as HTMLElement;
    await userEvent.click(within(row).getByRole("button", { name: "Approve" }));

    await waitFor(() => expect(screen.queryByText("Approve a bill")).not.toBeInTheDocument());
    expect(screen.getByText("Approve reopening a closed period")).toBeVisible();
    const call = server.calls.find((c) => c.path.endsWith("/commands/payables.bill.decide"));
    expect(call?.body).toMatchObject({ payload: { bill_id: "bill-1", decision: "APPROVE" } });
  });

  it("rejects through the generic approval command", async () => {
    const server = makeServer({ approvals: [approval({ approval_id: REOPEN })] });
    install(server);
    renderTasks();
    await userEvent.click(await screen.findByRole("button", { name: "Reject" }));
    await waitFor(() =>
      expect(screen.queryByText("Approve reopening a closed period")).not.toBeInTheDocument(),
    );
    const call = server.calls.find((c) => c.path.endsWith("/commands/workflow.approval.decide"));
    expect(call?.body).toMatchObject({ payload: { approval_id: REOPEN, decision: "REJECT" } });
    expect(await screen.findByText(/Nothing is waiting on you/)).toBeVisible();
  });

  it("shows a denied approval in words and keeps the row", async () => {
    const server = makeServer({
      approvals: [approval({ approval_id: REOPEN })],
      decide: () => denied(),
    });
    install(server);
    renderTasks();
    await userEvent.click(await screen.findByRole("button", { name: "Approve" }));

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent(/You don’t have permission to decide this/);
    expect(alert).not.toHaveTextContent("FORBIDDEN");
    expect(screen.getByText("Approve reopening a closed period")).toBeVisible();
    expect(screen.getByRole("button", { name: "Approve" })).toBeEnabled();
  });

  it("sends payment approvals to their own page instead of deciding the bare approval", async () => {
    const server = makeServer({
      approvals: [
        approval({
          approval_id: REOPEN,
          operation: "payments.release",
          source_kind: "payment_intents",
          source_id: PAYMENT,
          amount: "90.0000",
          currency: "USD",
        }),
      ],
    });
    install(server);
    renderTasks();
    expect(await screen.findByText("Approve a payment")).toBeVisible();
    expect(screen.getByText("USD 90.0000")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Approve" })).not.toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Review" })).toHaveAttribute(
      "href",
      `/app/money/payments/approve?intent=${PAYMENT}&approval=${REOPEN}`,
    );
  });

  it("links a bill approval to the bill itself", async () => {
    install(makeServer({ approvals: [bill()] }));
    renderTasks();
    expect(await screen.findByRole("link", { name: "Open" })).toHaveAttribute(
      "href",
      "/app/money/bills/bill-1",
    );
  });

  it("shows what will happen before accepting a suggestion, and only then posts", async () => {
    const server = makeServer({ suggestions: [journalSuggestion] });
    install(server);
    renderTasks();
    await userEvent.click(await screen.findByRole("button", { name: "Accept" }));

    const dialog = await screen.findByRole("dialog", { name: "Accept this suggestion?" });
    expect(within(dialog).getByText("Office rent for November")).toBeVisible();
    expect(within(dialog).getByText("2026-11-01")).toBeVisible();
    expect(within(dialog).getByText(/Account number 6100/)).toBeVisible();
    await waitFor(() => expect(within(dialog).getByText("EUR 1200.0000")).toBeVisible());
    expect(within(dialog).queryByText(/agg-1/)).not.toBeInTheDocument();
    expect(server.calls.filter((c) => c.path.includes("/accept"))).toHaveLength(0);

    await userEvent.click(within(dialog).getByRole("button", { name: "Accept" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(server.calls.filter((c) => c.path.includes("/accept"))).toHaveLength(1);
    await waitFor(() =>
      expect(screen.queryByText("Post a suggested journal entry")).not.toBeInTheDocument(),
    );
  });

  it("keeps the row and shows an inline error when accepting is denied", async () => {
    const server = makeServer({
      suggestions: [journalSuggestion],
      accept: () => json({ submitted: false, authorization_denied: true, status: null }),
    });
    install(server);
    renderTasks();
    await userEvent.click(await screen.findByRole("button", { name: "Accept" }));
    const dialog = await screen.findByRole("dialog");
    await userEvent.click(within(dialog).getByRole("button", { name: "Accept" }));

    expect(await within(dialog).findByRole("alert")).toHaveTextContent(/don’t have permission/);
    await userEvent.click(within(dialog).getByRole("button", { name: "Not now" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(screen.getByText("Post a suggested journal entry")).toBeVisible();
  });

  it("keeps the dialog open with an inline error when accepting fails on the server", async () => {
    const server = makeServer({
      suggestions: [journalSuggestion],
      accept: () => json({ error: "Period is closed" }, 400),
    });
    install(server);
    renderTasks();
    await userEvent.click(await screen.findByRole("button", { name: "Accept" }));
    const dialog = await screen.findByRole("dialog");
    await userEvent.click(within(dialog).getByRole("button", { name: "Accept" }));
    expect(await within(dialog).findByRole("alert")).toBeVisible();
    expect(screen.getByRole("dialog")).toBeVisible();
  });

  it("hides a declined suggestion for the session and offers no Accept for types the server refuses", async () => {
    const server = makeServer({
      suggestions: [
        {
          ...journalSuggestion,
          id: "cat-1",
          suggestion_type: "CATEGORIZATION",
          payload: { title: "Likely software" },
        },
      ],
    });
    install(server);
    renderTasks();
    expect(await screen.findByText("Review a suggested category")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Accept" })).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Not now" }));
    expect(screen.queryByText("Review a suggested category")).not.toBeInTheDocument();
    expect(server.calls).toHaveLength(0);
  });

  it("shows one sentence and one action when nothing is waiting", async () => {
    install(makeServer());
    renderTasks();
    expect(await screen.findByText(/Nothing is waiting on you/)).toBeVisible();
    expect(screen.getByRole("button", { name: "Go to Money" })).toBeVisible();
  });

  it("shows a loading state, then an inline error with a retry", async () => {
    const server = makeServer({ failLists: true });
    install(server);
    renderTasks();
    expect(screen.getByRole("status", { name: "Loading decisions" })).toBeVisible();
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent(/Couldn’t load your decisions/);
    server.failLists = false;
    server.approvals = [approval({ approval_id: REOPEN })];
    await userEvent.click(within(alert).getByRole("button", { name: "Try again" }));
    expect(await screen.findByText("Approve reopening a closed period")).toBeVisible();
  });
});
