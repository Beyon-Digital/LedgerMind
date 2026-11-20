import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import { BillMatchSection } from "./BillMatchSection";
import type {
  BillLine,
  BillMatchRow,
  FundableReceiptLine,
  MatchLineRow,
  MatchPolicy,
} from "./matchApi";
import { MatchBillDialog, type BillToMatch } from "./MatchBillDialog";
import type { PoLineRow, PurchaseOrderRow } from "./purchasesApi";

const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });
const ok = (data: unknown) => json({ ok: true, data });
const page = (items: unknown[]) => ok({ items, next_cursor: null });

const BOOK = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee";
const PO = "11111111-1111-4111-8111-111111111111";
const ACME = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";

const BILL: BillToMatch & { lifecycle: string } = {
  bill_id: "b-1",
  header_id: "h-1",
  party_id: ACME,
  currency: "EUR",
  book_id: BOOK,
  vendor_reference: "INV-77",
  lifecycle: "RECEIVED",
};

const order = (over: Partial<PurchaseOrderRow> = {}): PurchaseOrderRow => ({
  po_id: PO,
  po_ref: "PO-A",
  party_id: ACME,
  vendor_name: "Acme Supplies",
  currency: "EUR",
  committed_total: "100.0000",
  lifecycle: "PARTIALLY_RECEIVED",
  billing_state: "NONE",
  approval_id: null,
  book_id: BOOK,
  line_count: 2,
  lines_received: 1,
  lines_billed: 0,
  row_version: 3,
  created_at: "2026-06-10T10:00:00+00:00",
  ...over,
});

const poLine = (over: Partial<PoLineRow> = {}): PoLineRow => ({
  po_line_id: "l-widgets",
  seq: 1,
  line_kind: "GOODS",
  description: "Widgets",
  catalog_item_id: "cat-widget",
  item_sku: "WID",
  item_name: "Widget",
  stock_linked: true,
  stock_item_id: "item-1",
  uom_code: "EA",
  ordered_qty: "10",
  unit_price: "12.5",
  extended_amount: "125.0000",
  received_qty: "10",
  returned_qty: "0",
  net_received: "10",
  outstanding: "0",
  billed_qty: "4",
  billed_value: "50.0000",
  cancelled_qty: "0",
  over_tolerance_pct: "0",
  grni_qty: "10",
  account_id: null,
  account_number: null,
  account_name: null,
  ...over,
});

const billLine = (over: Partial<BillLine> = {}): BillLine => ({
  line_id: "bl-1",
  ordinal: 1,
  description: "Widgets on the invoice",
  quantity: "6",
  unit_price: "12.5000",
  source_line_ref: "po-line:l-widgets",
  ...over,
});

const receiptLine = (over: Partial<FundableReceiptLine> = {}): FundableReceiptLine => ({
  receipt_line_id: "rl-1",
  po_line_id: "l-widgets",
  receipt_id: "r-1",
  receipt_ref: "GRN-1",
  doc_date: "2026-06-15",
  seq: 1,
  kind: "GOODS_RECEIPT",
  quantity: "10",
  consumed: "4",
  free: "6",
  ...over,
});

const POLICY: MatchPolicy = {
  price_tolerance_pct: "5",
  qty_tolerance_pct: "0",
  scope: "BOOK",
  revision: 1,
};

const matchRow = (over: Partial<BillMatchRow> = {}): BillMatchRow => ({
  match_id: "m-1",
  bill_id: "b-1",
  status: "APPLIED",
  work_item_id: null,
  vendor_reference: "INV-77",
  vendor_name: "Acme Supplies",
  currency: "EUR",
  declared_total: "75.0000",
  bill_lifecycle: "APPROVED",
  line_count: 1,
  breach_count: 0,
  po_ids: [PO],
  decided_by_id: null,
  created_at: "2026-06-21T09:00:00+00:00",
  updated_at: "2026-06-21T09:00:00+00:00",
  ...over,
});

const matchLine = (over: Partial<MatchLineRow> = {}): MatchLineRow => ({
  match_line_id: "ml-1",
  seq: 1,
  mode: "TWO_WAY",
  bill_line_id: "bl-1",
  bill_description: "Widgets on the invoice",
  po_id: PO,
  po_ref: "PO-A",
  po_line_id: "l-widgets",
  po_line_seq: 1,
  po_description: "Widgets",
  declared_qty: "6",
  billed_qty: "6",
  qty_variance: "0",
  qty_variance_pct: "0",
  po_unit_price: "12.5",
  bill_unit_price: "14",
  price_variance: "1.5",
  price_variance_pct: "12",
  po_basis_amount: "75.0000",
  bill_basis_amount: "84.0000",
  tolerance_state: "BREACH",
  ...over,
});

interface Sent {
  op: string;
  key: string;
  payload: Record<string, unknown>;
}
let sent: Sent[];
let orders: PurchaseOrderRow[];
let orderLines: PoLineRow[];
let billLines: BillLine[];
let receiptLines: FundableReceiptLine[];
let policy: MatchPolicy | null;
let matches: BillMatchRow[];
let matchLines: MatchLineRow[];
let matchesReply: (() => Response) | null;
let billLinesReply: (() => Response) | null;
let matchLinesReply: (() => Response) | null;
let commandReply: (op: string) => Response;

const succeeded = (result: Record<string, unknown> = {}) =>
  json({ receipt: { state: "SUCCEEDED", result }, effects: [] });
const refused = (reason: string) =>
  json({
    receipt: { state: "DENIED", error_code: "FORBIDDEN", error_reason: reason },
    effects: [],
  });
const matched = (status: string, id = "m-1") => succeeded({ match: { match_id: id, status } });

beforeEach(() => {
  sent = [];
  orders = [order()];
  orderLines = [
    poLine(),
    poLine({
      po_line_id: "l-cable",
      seq: 2,
      description: "Cable",
      uom_code: "M",
      net_received: "5",
      billed_qty: "0",
      unit_price: "3",
    }),
    poLine({
      po_line_id: "l-done",
      seq: 3,
      description: "Done",
      net_received: "2",
      billed_qty: "2",
    }),
  ];
  billLines = [billLine()];
  receiptLines = [receiptLine()];
  policy = POLICY;
  matches = [];
  matchLines = [matchLine()];
  matchesReply = null;
  billLinesReply = null;
  matchLinesReply = null;
  commandReply = () => matched("APPLIED");
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "token",
    getTenantId: () => "tenant-1",
    fetchImpl: vi.fn(async (input: RequestInfo | URL, init: RequestInit = {}) => {
      const url = new URL(String(input));
      const path = url.pathname;
      if (path.includes("/commands/")) {
        const op = path.split("/commands/")[1] ?? "";
        const body = JSON.parse(String(init.body ?? "{}")) as {
          idempotency_key: string;
          payload: Record<string, unknown>;
        };
        sent.push({ op, key: body.idempotency_key, payload: body.payload });
        return commandReply(op);
      }
      if (path.includes("/outcomes/")) return json({}, 503);
      if (path.endsWith("/context/active_primary_book")) return ok(BOOK);
      if (path.endsWith("/commercial/list_lines")) {
        return billLinesReply ? billLinesReply() : page(billLines);
      }
      if (path.endsWith("/procurement/list_pos")) {
        const party = url.searchParams.get("party_id");
        return page(orders.filter((o) => !party || o.party_id === party));
      }
      if (path.endsWith("/procurement/list_po_lines")) return page(orderLines);
      if (path.endsWith("/procurement/list_receipt_lines")) return page(receiptLines);
      if (path.endsWith("/procurement/match_policy")) return ok({ policy });
      if (path.endsWith("/procurement/list_matches")) {
        if (matchesReply) return matchesReply();
        return page(matches);
      }
      if (path.endsWith("/procurement/list_match_lines")) {
        return matchLinesReply ? matchLinesReply() : page(matchLines);
      }
      throw new Error(`Unexpected call: ${path}`);
    }) as typeof fetch,
  });
});

afterEach(() => {
  cleanup();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

function mount(ui: React.JSX.Element) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  return render(<QueryClientProvider client={client}>{ui}</QueryClientProvider>);
}

const dialog = (props: Partial<React.ComponentProps<typeof MatchBillDialog>> = {}) => (
  <MatchBillDialog bill={BILL} onOpenChange={() => undefined} onDone={() => undefined} {...props} />
);

/** Open a Radix select by its label and take the option with this name. */
async function choose(label: RegExp | string, option: RegExp | string) {
  await userEvent.click(await screen.findByRole("combobox", { name: label }));
  await userEvent.click(await screen.findByRole("option", { name: option }));
}

describe("Match to purchase order", () => {
  it("starts on the only matchable order and the order line the bill line names", async () => {
    mount(dialog());
    expect(await screen.findByRole("combobox", { name: /Purchase order/ })).toHaveTextContent(
      "Order PO-A",
    );
    expect(await screen.findByRole("combobox", { name: /Order line/ })).toHaveTextContent(
      "Widgets · 6 EA to bill",
    );
    expect(
      screen.getByText(
        "The tolerance is 5% on price and 0% on quantity. A line outside it waits for an approver.",
      ),
    ).toBeInTheDocument();
    expect(document.body.textContent).not.toMatch(/l-widgets|bl-1|cat-widget/);
  });

  it("offers only this vendor's orders in the bill's currency with goods received", async () => {
    orders = [
      order(),
      order({ po_id: "p-2", po_ref: "PO-B", lifecycle: "RECEIVED" }),
      order({ po_id: "p-3", po_ref: "PO-USD", currency: "USD" }),
      order({ po_id: "p-4", po_ref: "PO-DRAFT", lifecycle: "DRAFT" }),
      order({ po_id: "p-5", po_ref: "PO-OTHER", party_id: "someone-else" }),
    ];
    mount(dialog());
    await userEvent.click(await screen.findByRole("combobox", { name: /Purchase order/ }));
    const names = (await screen.findAllByRole("option")).map((o) => o.textContent ?? "");
    expect(names).toHaveLength(2);
    expect(names[0]).toContain("PO-A");
    expect(names[1]).toContain("PO-B");
  });

  it("says in words how a bill's price and quantity differ from the order, inside the tolerance", async () => {
    billLines = [billLine({ unit_price: "12.9000" })];
    mount(dialog());
    expect(
      await screen.findByText(
        "The bill charges 12.90 a unit against 12.50 on the order, more by 0.4 (3.2%).",
      ),
    ).toBeInTheDocument();
    expect(screen.getByText("Receipts fund all 6 billed.")).toBeInTheDocument();
    expect(screen.getByText("Inside the tolerance")).toBeInTheDocument();
    expect(screen.queryByText(/will wait for an approver/)).toBeNull();
  });

  it("says a line outside the tolerance will wait for an approver, before anything is sent", async () => {
    billLines = [billLine({ unit_price: "14.0000" })];
    mount(dialog());
    expect(await screen.findByText("Outside the tolerance")).toBeInTheDocument();
    expect(
      screen.getByText(/A line is outside the tolerance, so this match will wait for an approver/),
    ).toBeInTheDocument();
    expect(sent).toHaveLength(0);
  });

  it("says when there is no tolerance policy, so every difference waits", async () => {
    policy = null;
    mount(dialog());
    expect(
      await screen.findByText(
        "No tolerance is set for this book, so any difference from the order waits for an approver.",
      ),
    ).toBeInTheDocument();
  });

  it("sends the matched lines two-way and tells the person the bill is inside the tolerance", async () => {
    const onDone = vi.fn();
    const onOpenChange = vi.fn();
    mount(dialog({ onDone, onOpenChange }));
    await screen.findByText("Receipts fund all 6 billed.");
    await userEvent.click(screen.getByRole("button", { name: "Match bill" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.op).toBe("procurement.match.apply");
    expect(sent[0]?.payload).toEqual({
      bill_id: "b-1",
      lines: [{ bill_line_id: "bl-1", po_line_id: "l-widgets", mode: "TWO_WAY", allocations: [] }],
    });
    await waitFor(() =>
      expect(onDone).toHaveBeenCalledWith(
        "The bill is matched to the order and is inside the tolerance.",
      ),
    );
    expect(onOpenChange).toHaveBeenCalledWith(false);
  });

  it("tells the person a match outside the tolerance is recorded and waits for an approver", async () => {
    commandReply = () => matched("PENDING_TOLERANCE");
    const onDone = vi.fn();
    mount(dialog({ onDone }));
    await screen.findByText("Receipts fund all 6 billed.");
    await userEvent.click(screen.getByRole("button", { name: "Match bill" }));
    await waitFor(() =>
      expect(onDone).toHaveBeenCalledWith(
        "The bill is matched, but a line is outside the tolerance. An approver has to approve or reject the match before the bill can be posted.",
      ),
    );
  });

  it("matches three-way against named receipt lines with exact quantities", async () => {
    billLines = [billLine({ quantity: "6" })];
    receiptLines = [
      receiptLine({ receipt_line_id: "rl-1", free: "2", quantity: "2", consumed: "0" }),
      receiptLine({
        receipt_line_id: "rl-2",
        receipt_ref: "GRN-2",
        doc_date: "2026-06-18",
        free: "5",
        quantity: "8",
        consumed: "3",
      }),
    ];
    mount(dialog());
    await screen.findByText("Receipts fund all 6 billed.");
    await choose(/How to check it/, /Three-way/);
    await userEvent.type(await screen.findByLabelText(/Receipt GRN-1/), "2");
    await userEvent.type(screen.getByLabelText(/Receipt GRN-2/), "4");
    expect(screen.getByText("2 left to bill, of 2 received.")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Match bill" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.payload).toEqual({
      bill_id: "b-1",
      lines: [
        {
          bill_line_id: "bl-1",
          po_line_id: "l-widgets",
          mode: "THREE_WAY",
          allocations: [
            { receipt_line_id: "rl-1", qty: "2" },
            { receipt_line_id: "rl-2", qty: "4" },
          ],
        },
      ],
    });
  });

  it("says a three-way entry that takes more than the bill claims is a variance, not inside the tolerance", async () => {
    billLines = [billLine({ quantity: "4" })];
    mount(dialog());
    await screen.findByText("Receipts fund all 4 billed.");
    await choose(/How to check it/, /Three-way/);
    await userEvent.type(await screen.findByLabelText(/Receipt GRN-1/), "6");
    expect(
      await screen.findByText("Receipts fund 6, which is 2 more than the 4 billed (50% over)."),
    ).toBeInTheDocument();
    expect(screen.getByText("Outside the tolerance")).toBeInTheDocument();
    expect(screen.queryByText("Inside the tolerance")).toBeNull();
    expect(screen.getByText(/this match will wait for an approver/)).toBeInTheDocument();
  });

  it("says why a three-way entry cannot be sent and sends nothing", async () => {
    mount(dialog());
    await screen.findByText("Receipts fund all 6 billed.");
    await choose(/How to check it/, /Three-way/);
    await userEvent.type(await screen.findByLabelText(/Receipt GRN-1/), "9");
    expect(screen.getByText("Receipt GRN-1 has only 6 left to bill.")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Match bill" }));
    expect(
      await screen.findByText("Widgets on the invoice: Receipt GRN-1 has only 6 left to bill."),
    ).toBeInTheDocument();
    expect(sent).toHaveLength(0);
  });

  it("will not send a match with no line matched", async () => {
    billLines = [billLine({ source_line_ref: null })];
    mount(dialog());
    await screen.findByRole("combobox", { name: /Order line/ });
    await userEvent.click(screen.getByRole("button", { name: "Match bill" }));
    expect(
      await screen.findByText("Choose an order line for at least one line of the bill."),
    ).toBeInTheDocument();
    expect(sent).toHaveLength(0);
  });

  it("will not match two bill lines to one order line", async () => {
    billLines = [
      billLine({ line_id: "bl-1", source_line_ref: "po-line:l-widgets" }),
      billLine({ line_id: "bl-2", ordinal: 2, description: "More widgets", source_line_ref: null }),
    ];
    mount(dialog());
    await screen.findByText("Receipts fund all 6 billed.");
    const groups = await screen.findAllByRole("combobox", { name: /Order line/ });
    await userEvent.click(groups[1]!);
    await userEvent.click(await screen.findByRole("option", { name: /Widgets/ }));
    await userEvent.click(screen.getByRole("button", { name: "Match bill" }));
    expect(
      await screen.findByText('"Widgets" is matched to more than one bill line.'),
    ).toBeInTheDocument();
    expect(sent).toHaveLength(0);
  });

  it("explains a refusal in words, never the reason code", async () => {
    commandReply = () => refused("billable_exceeded:l-widgets");
    mount(dialog());
    await screen.findByText("Receipts fund all 6 billed.");
    await userEvent.click(screen.getByRole("button", { name: "Match bill" }));
    expect(
      await screen.findByText(
        "There is not enough received and unbilled quantity on that order line. Lower the quantity on the bill, or receive the goods first.",
      ),
    ).toBeInTheDocument();
    expect(document.body.textContent).not.toMatch(/billable_exceeded/);
  });

  it("keeps the same key when it cannot tell whether the match was recorded", async () => {
    commandReply = () => json({}, 503);
    mount(dialog());
    await screen.findByText("Receipts fund all 6 billed.");
    await userEvent.click(screen.getByRole("button", { name: "Match bill" }));
    expect(
      await screen.findByText(/we could not confirm whether this was recorded/),
    ).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Match bill" }));
    await waitFor(() => expect(sent.length).toBeGreaterThanOrEqual(2));
    const keys = new Set(sent.map((s) => s.key));
    expect(keys.size).toBe(1);
  });

  it("says when the vendor has no order with goods received", async () => {
    orders = [order({ lifecycle: "APPROVED" })];
    mount(dialog());
    expect(
      await screen.findByText(
        "This vendor has no purchase order in EUR with goods received. Receive the goods against the order first, then match the bill.",
      ),
    ).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Match bill" })).toBeDisabled();
  });

  it("reports a bill it cannot read, with a retry", async () => {
    let fail = true;
    billLinesReply = () =>
      fail ? json({ error: { message: "The bill is unavailable." } }, 500) : page(billLines);
    mount(dialog());
    const alert = await screen.findByRole("alert");
    expect(screen.getByRole("button", { name: "Match bill" })).toBeDisabled();
    fail = false;
    await userEvent.click(within(alert).getByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("combobox", { name: /Order line/ })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Match bill" })).toBeEnabled();
  });
});

describe("the match on a bill", () => {
  const section = (lifecycle = "RECEIVED") => <BillMatchSection bill={{ ...BILL, lifecycle }} />;

  it("offers Match to purchase order for a bill that has none", async () => {
    mount(section());
    expect(
      await screen.findByText(/This bill is not matched to a purchase order/),
    ).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Match to purchase order" }));
    expect(
      await screen.findByRole("dialog", { name: "Match to purchase order" }),
    ).toBeInTheDocument();
  });

  it("does not offer a match once the bill is posted", async () => {
    mount(section("POSTED"));
    expect(
      await screen.findByText("This bill was not matched to a purchase order."),
    ).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Match to purchase order" })).toBeNull();
  });

  it("shows an applied match with each line's variance and the verdict in words", async () => {
    matches = [matchRow()];
    matchLines = [
      matchLine({
        tolerance_state: "WITHIN",
        bill_unit_price: "12.5",
        price_variance: "0",
        price_variance_pct: "0",
      }),
    ];
    mount(section("APPROVED"));
    expect(await screen.findByText("Matched")).toBeInTheDocument();
    const lines = within(await screen.findByRole("list", { name: "Matched lines" }));
    expect(lines.getByText("Widgets on the invoice")).toBeInTheDocument();
    expect(lines.getByText(/Matched to order PO-A, line 1: Widgets · two-way/)).toBeInTheDocument();
    expect(lines.getByText("Inside the tolerance")).toBeInTheDocument();
    expect(lines.getByText("Unit price on the bill").nextElementSibling).toHaveTextContent("12.50");
    expect(screen.queryByRole("button", { name: "Approve match" })).toBeNull();
  });

  it("says a match outside the tolerance waits for an approver and blocks posting", async () => {
    matches = [matchRow({ status: "PENDING_TOLERANCE", breach_count: 1 })];
    mount(section("APPROVED"));
    expect(await screen.findByText("Waiting for a decision")).toBeInTheDocument();
    expect(
      screen.getByText(
        /One line is outside the tolerance, so this match waits for an approver\. The bill cannot be posted until the match is approved or rejected\./,
      ),
    ).toBeInTheDocument();
    expect(await screen.findByText("Outside the tolerance")).toBeInTheDocument();
  });

  it("approves a match with one command", async () => {
    matches = [matchRow({ status: "PENDING_TOLERANCE", breach_count: 2 })];
    commandReply = () => matched("APPLIED");
    mount(section("APPROVED"));
    expect(await screen.findByText(/2 lines are outside the tolerance/)).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Approve match" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.op).toBe("procurement.match.decide");
    expect(sent[0]?.payload).toEqual({ match_id: "m-1", decision: "APPROVE", reason: null });
  });

  it("asks before rejecting, says it cannot be undone, and sends the reason", async () => {
    matches = [matchRow({ status: "PENDING_TOLERANCE", breach_count: 1 })];
    commandReply = () => matched("REJECTED");
    mount(section("APPROVED"));
    await userEvent.click(await screen.findByRole("button", { name: "Reject match" }));
    const confirm = within(await screen.findByRole("dialog"));
    expect(confirm.getByText("Reject the match on bill INV-77?")).toBeInTheDocument();
    expect(confirm.getByText("You cannot undo this.")).toBeInTheDocument();
    expect(sent).toHaveLength(0);
    await userEvent.type(confirm.getByLabelText("Reason"), "Wrong price");
    await userEvent.click(confirm.getByRole("button", { name: "Reject match" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.payload).toEqual({
      match_id: "m-1",
      decision: "REJECT",
      reason: "Wrong price",
    });
  });

  it("lets the person keep waiting instead of rejecting", async () => {
    matches = [matchRow({ status: "PENDING_TOLERANCE", breach_count: 1 })];
    mount(section("APPROVED"));
    await userEvent.click(await screen.findByRole("button", { name: "Reject match" }));
    await userEvent.click(await screen.findByRole("button", { name: "Keep waiting" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(sent).toHaveLength(0);
  });

  it("words a refused decision, never the reason code", async () => {
    matches = [matchRow({ status: "PENDING_TOLERANCE", breach_count: 1 })];
    commandReply = () => refused("match_not_pending:APPLIED");
    mount(section("APPROVED"));
    await userEvent.click(await screen.findByRole("button", { name: "Approve match" }));
    expect(
      await screen.findByText(
        "This match has already been decided. Reload the page to see where it stands.",
      ),
    ).toBeInTheDocument();
    expect(document.body.textContent).not.toMatch(/match_not_pending/);
  });

  it("says a rejected match took nothing off the order", async () => {
    matches = [matchRow({ status: "REJECTED", breach_count: 1 })];
    mount(section("APPROVED"));
    expect(await screen.findByText("Match rejected")).toBeInTheDocument();
    expect(
      screen.getByText("The match was rejected. Nothing on this bill was taken off the order."),
    ).toBeInTheDocument();
  });

  it("keeps the page when the match cannot be read and offers a retry", async () => {
    let fail = true;
    matchesReply = () =>
      fail ? json({ error: { message: "Matching is unavailable." } }, 500) : page([]);
    mount(section());
    const alert = await screen.findByRole("alert");
    fail = false;
    await userEvent.click(within(alert).getByRole("button", { name: "Try again" }));
    expect(
      await screen.findByText(/This bill is not matched to a purchase order/),
    ).toBeInTheDocument();
  });

  it("shows the match lines' own error and a retry", async () => {
    matches = [matchRow()];
    let fail = true;
    matchLinesReply = () =>
      fail ? json({ error: { message: "Lines unavailable." } }, 500) : page(matchLines);
    mount(section("APPROVED"));
    const alert = await screen.findByRole("alert");
    fail = false;
    await userEvent.click(within(alert).getByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("list", { name: "Matched lines" })).toBeInTheDocument();
  });
});
