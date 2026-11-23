import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace, resolveActiveWorkspace } from "../../lib/active-workspace";
import type { BillMatchRow } from "../purchases/matchApi";
import { BillReviewPage } from "./BillReviewPage";

vi.mock("../../lib/accounting-api", () => ({
  accountingApi: {
    contacts: async () => ({
      contacts: [{ party_id: "party-1", name: "Acme Supplies" }],
    }),
  },
}));

const TENANT = "bill-review-tenant";
const BOOK = "book-1";
const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });
const ok = (data: unknown) => json({ ok: true, data });
const page = (items: unknown[]) => ok({ items, next_cursor: null });

const bill = (lifecycle: string) => ({
  bill_id: "b-1",
  header_id: "h-1",
  party_id: "party-1",
  book_id: BOOK,
  vendor_reference: "INV-77",
  vendor_invoice_date: "2026-06-01",
  currency: "EUR",
  declared_total: "75.0000",
  lifecycle,
  duplicate_state: "NONE",
  planned_accounting_date: "2026-06-15",
  evidence_id: null,
  document_number: null,
});

const match = (over: Partial<BillMatchRow> = {}): BillMatchRow => ({
  match_id: "m-1",
  bill_id: "b-1",
  status: "PENDING_TOLERANCE",
  work_item_id: null,
  vendor_reference: "INV-77",
  vendor_name: "Acme Supplies",
  currency: "EUR",
  declared_total: "75.0000",
  bill_lifecycle: "APPROVED",
  line_count: 1,
  breach_count: 1,
  po_ids: [],
  decided_by_id: null,
  created_at: "2026-06-21T09:00:00+00:00",
  updated_at: "2026-06-21T09:00:00+00:00",
  ...over,
});

interface Sent {
  op: string;
  payload: Record<string, unknown>;
}
let sent: Sent[];
let lifecycle: string;
let matches: BillMatchRow[];
let commandReply: (op: string) => Response;
let client: QueryClient;

beforeEach(() => {
  sent = [];
  lifecycle = "APPROVED";
  matches = [];
  commandReply = () => json({ receipt: { state: "SUCCEEDED", result: {} }, effects: [] });
  clearWorkspace();
  resolveActiveWorkspace({
    tenant_mappings: [{ tenant_id: TENANT }],
    active_tenant_context: TENANT,
  });
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "token",
    getTenantId: () => TENANT,
    fetchImpl: vi.fn(async (input: RequestInfo | URL, init: RequestInit = {}) => {
      const url = new URL(String(input));
      const path = url.pathname;
      if (path.includes("/commands/")) {
        const body = JSON.parse(String(init.body ?? "{}")) as { payload: Record<string, unknown> };
        sent.push({ op: path.split("/commands/")[1] ?? "", payload: body.payload });
        return commandReply(path);
      }
      if (path.includes("/outcomes/")) return json({}, 503);
      if (path.endsWith("/context/active_primary_book")) return ok(BOOK);
      if (path.endsWith("/payables/get_bill")) return ok({ bill: bill(lifecycle), events: [] });
      if (path.endsWith("/commercial/get_header")) return ok({ row_version: 4 });
      if (path.endsWith("/procurement/list_matches")) return page(matches);
      if (path.endsWith("/procurement/list_match_lines")) return page([]);
      throw new Error(`Unexpected call: ${path}`);
    }) as typeof fetch,
  });
  client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
});

afterEach(() => {
  cleanup();
  client?.clear();
  clearWorkspace();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

function mount() {
  return render(
    <QueryClientProvider client={client}>
      <BillReviewPage billId="b-1" />
    </QueryClientProvider>,
  );
}

const postButton = () => screen.getByRole("button", { name: "Post to the books" });

describe("a bill's review page and its purchase order match", () => {
  it("cannot post while the match waits for a decision, and says why", async () => {
    matches = [match()];
    mount();
    expect(await screen.findByText("Waiting for a decision")).toBeInTheDocument();
    await waitFor(() => expect(postButton()).toBeDisabled());
    expect(
      screen.getByText(
        "This bill's match to the purchase order is waiting for a decision. Approve or reject the match before posting.",
      ),
    ).toBeInTheDocument();
  });

  it("posts once the match is decided", async () => {
    matches = [match({ status: "APPLIED", breach_count: 0 })];
    const user = userEvent.setup();
    mount();
    expect(await screen.findByText("Matched")).toBeInTheDocument();
    await waitFor(() => expect(postButton()).toBeEnabled());
    await user.click(postButton());
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.op).toBe("payables.bill.post");
    expect(sent[0]?.payload).toMatchObject({ bill_id: "b-1", expected_version: 4 });
  });

  it("posts a bill that was never matched", async () => {
    const user = userEvent.setup();
    mount();
    await screen.findByText(/This bill is not matched to a purchase order/);
    await waitFor(() => expect(postButton()).toBeEnabled());
    await user.click(postButton());
    await waitFor(() => expect(sent).toHaveLength(1));
  });

  it("explains a post the server refused because a match is waiting, not the reason code", async () => {
    commandReply = () =>
      json({
        receipt: {
          state: "DENIED",
          error_code: "FORBIDDEN",
          error_reason: "command:match_pending:m-9",
        },
        effects: [],
      });
    const user = userEvent.setup();
    mount();
    await screen.findByText(/This bill is not matched to a purchase order/);
    await waitFor(() => expect(postButton()).toBeEnabled());
    await user.click(postButton());
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent(
      "This bill's match to the purchase order is waiting for a decision. An approver has to approve or reject the match before the bill can be posted.",
    );
    expect(document.body.textContent).not.toMatch(/match_pending|m-9/);
  });

  it("shows a refusal instead of reloading as if the post had worked", async () => {
    commandReply = () =>
      json({
        receipt: { state: "DENIED", error_code: "FORBIDDEN", error_reason: "book_mismatch" },
        effects: [],
      });
    const user = userEvent.setup();
    mount();
    await screen.findByText(/This bill is not matched to a purchase order/);
    await waitFor(() => expect(postButton()).toBeEnabled());
    await user.click(postButton());
    expect(await screen.findByRole("alert")).not.toBeEmptyDOMElement();
    expect(postButton()).toBeInTheDocument();
  });
});
