import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import { PurchaseOrderPage } from "./PurchaseOrderPage";
import type { BillMatchRow, GrniTieOut } from "./matchApi";
import type {
  PoEventRow,
  PoLifecycle,
  PoLineRow,
  PurchaseOrderRow,
  ReceiptRow,
} from "./purchasesApi";

const PO = "11111111-1111-4111-8111-111111111111";
const ACME = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";

const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });
const ok = (data: unknown) => json({ ok: true, data });
const page = (items: unknown[]) => ok({ items, next_cursor: null });

const order = (lifecycle: PoLifecycle, over: Partial<PurchaseOrderRow> = {}): PurchaseOrderRow => ({
  po_id: PO,
  po_ref: "PO-A",
  party_id: ACME,
  vendor_name: "Acme Supplies",
  currency: "EUR",
  committed_total: "239.4568",
  lifecycle,
  billing_state: "PARTIAL",
  approval_id: null,
  book_id: null,
  line_count: 2,
  lines_received: 1,
  lines_billed: 0,
  row_version: 3,
  created_at: "2026-06-10T10:00:00+00:00",
  ...over,
});

const LINES: PoLineRow[] = [
  {
    po_line_id: "l-1",
    seq: 1,
    line_kind: "GOODS",
    description: "Widgets",
    catalog_item_id: "c-1",
    item_sku: "WID-1",
    item_name: "Widget",
    stock_linked: true,
    stock_item_id: "i-1",
    uom_code: "EA",
    ordered_qty: "10",
    unit_price: "12.34567891",
    extended_amount: "123.4568",
    received_qty: "10",
    returned_qty: "0",
    net_received: "10",
    outstanding: "0",
    billed_qty: "4",
    billed_value: "49.3827",
    cancelled_qty: "0",
    over_tolerance_pct: "5",
    grni_qty: "0",
    account_id: null,
    account_number: null,
    account_name: null,
  },
  {
    po_line_id: "l-2",
    seq: 2,
    line_kind: "SERVICE",
    description: "Installation",
    catalog_item_id: null,
    item_sku: null,
    item_name: null,
    stock_linked: false,
    stock_item_id: null,
    uom_code: null,
    ordered_qty: "5.5",
    unit_price: "2",
    extended_amount: "11.0000",
    received_qty: "2",
    returned_qty: "1",
    net_received: "1",
    outstanding: "3.5",
    billed_qty: "0",
    billed_value: "0.0000",
    cancelled_qty: "1",
    over_tolerance_pct: "0",
    grni_qty: "0",
    account_id: "acc-1",
    account_number: "6100",
    account_name: "Office supplies",
  },
];

const receipt = (over: Partial<ReceiptRow>): ReceiptRow => ({
  receipt_id: "r-1",
  po_id: PO,
  po_ref: "PO-A",
  party_id: ACME,
  vendor_name: "Acme Supplies",
  doc_kind: "RECEIPT",
  receipt_ref: "GRN-1",
  doc_date: "2026-06-15",
  lifecycle: "POSTED",
  line_count: 1,
  goods_line_count: 1,
  total_value: "123.4568",
  currency: "EUR",
  stocked: true,
  stock_movement_count: 1,
  created_at: "2026-06-15T09:00:00+00:00",
  ...over,
});

const BOOK = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee";
const MAIN = {
  warehouse_id: "21111111-1111-4111-8111-111111111111",
  code: "MAIN",
  name: "Main warehouse",
  lifecycle: "ACTIVE",
  row_version: 0,
  location_count: 1,
  on_hand_value: "0.0000",
};
const account = (number: string, name: string) => ({
  account_id: `acct-${number}`,
  account_number: number,
  account_name: name,
});
const DEFAULTS = {
  book_id: BOOK,
  accounts: {
    inventory: account("1300", "Inventory"),
    cogs: account("5100", "Cost of goods sold"),
    stock_adjustment: account("5999", "Stock adjustments"),
    grni: account("2999", "Goods received not invoiced"),
  },
  costing_policy: {
    policy_id: "66666666-6666-4666-8666-666666666666",
    method: "WEIGHTED_AVERAGE",
    version: 1,
    effective_from: "2026-01-01",
  },
};
const RECEIPT_LINES = [
  {
    receipt_line_id: "rl-1",
    po_line_id: "l-2",
    seq: 1,
    kind: "SERVICE_ACCEPTANCE",
    quantity: "2",
    unit_price: "2",
    value_amount: "4.0000",
  },
];

const TIE_OUT: GrniTieOut = {
  book_id: BOOK,
  accrued_receipt_value: "123.4568",
  billed_po_basis: "49.3827",
  billed_bill_basis: "50.0000",
  unbilled_accrual: "74.0741",
  expected_grni_balance: "73.4568",
  gl_grni_balance: "73.4568",
  agrees: true,
};

const MATCH: BillMatchRow = {
  match_id: "m-1",
  bill_id: "b-1",
  status: "APPLIED",
  work_item_id: null,
  vendor_reference: "INV-77",
  vendor_name: "Acme Supplies",
  currency: "EUR",
  declared_total: "50.0000",
  bill_lifecycle: "APPROVED",
  line_count: 1,
  breach_count: 0,
  po_ids: [PO],
  decided_by_id: null,
  created_at: "2026-06-21T09:00:00+00:00",
  updated_at: "2026-06-21T09:00:00+00:00",
};

const EVENTS: PoEventRow[] = [
  { event_id: "e-1", seq: 1, kind: "CREATED", created_at: "2026-06-10T10:00:00+00:00" },
  { event_id: "e-2", seq: 2, kind: "SUBMITTED", created_at: "2026-06-10T10:05:00+00:00" },
  { event_id: "e-3", seq: 3, kind: "APPROVED", created_at: "2026-06-11T08:00:00+00:00" },
];

interface Call {
  path: string;
  url: URL;
  key: string | null;
  payload: Record<string, unknown> | null;
}
let calls: Call[];
let header: () => Response;
let linesReply: () => Response;
let receipts: ReceiptRow[];
let matches: BillMatchRow[];
let tieOutReply: () => Response;
let commandReply: (op: string) => Response;
let client: QueryClient;

const commandsOf = (op: string) => calls.filter((c) => c.path.endsWith(`/commands/${op}`));
const succeeded = () =>
  json({ receipt: { state: "SUCCEEDED", result: { po: { po_id: PO } } }, effects: [] });
const refused = (reason: string) =>
  json({
    receipt: { state: "DENIED", error_code: "FORBIDDEN", error_reason: reason },
    effects: [],
  });

beforeEach(() => {
  calls = [];
  header = () => page([order("PARTIALLY_RECEIVED")]);
  linesReply = () => page(LINES);
  receipts = [
    receipt({}),
    receipt({
      receipt_id: "r-2",
      receipt_ref: "GRN-2",
      doc_date: "2026-06-20",
      stocked: false,
      total_value: "4.0000",
    }),
    receipt({
      receipt_id: "r-3",
      doc_kind: "RETURN",
      receipt_ref: "RET-1",
      doc_date: "2026-06-25",
      goods_line_count: 0,
      stocked: false,
      total_value: "1.0000",
    }),
  ];
  matches = [];
  tieOutReply = () => ok(TIE_OUT);
  commandReply = succeeded;
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "token",
    getTenantId: () => "tenant-1",
    fetchImpl: vi.fn(async (input: RequestInfo | URL, init: RequestInit = {}) => {
      const url = new URL(String(input));
      const body =
        typeof init.body === "string"
          ? (JSON.parse(init.body) as {
              idempotency_key?: string;
              payload?: Record<string, unknown>;
            })
          : null;
      calls.push({
        path: url.pathname,
        url,
        key: body?.idempotency_key ?? null,
        payload: body?.payload ?? null,
      });
      const path = url.pathname;
      if (path.includes("/commands/")) return commandReply(path.split("/commands/")[1] ?? "");
      if (path.includes("/outcomes/")) return json({}, 503);
      if (path.endsWith("/procurement/list_pos")) return header();
      if (path.endsWith("/procurement/list_po_lines")) return linesReply();
      if (path.endsWith("/procurement/list_receipts")) return page(receipts);
      if (path.endsWith("/procurement/list_matches")) return page(matches);
      if (path.endsWith("/procurement/match_tie_out")) return tieOutReply();
      if (path.endsWith("/procurement/get_po")) return ok({ po: {}, lines: [], events: EVENTS });
      if (path.endsWith("/procurement/get_receipt")) {
        return ok({ receipt: {}, lines: RECEIPT_LINES, events: [] });
      }
      if (path.endsWith("/context/active_primary_book")) return ok(BOOK);
      if (path.endsWith("/inventory/list_warehouses")) return page([MAIN]);
      if (path.endsWith("/inventory/list_locations")) return page([]);
      if (path.endsWith("/inventory/stock_defaults")) return ok(DEFAULTS);
      throw new Error(`Unexpected transport call: ${path}`);
    }) as typeof fetch,
  });
  client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
});

afterEach(() => {
  cleanup();
  client.clear();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

function mount() {
  return render(
    <QueryClientProvider client={client}>
      <PurchaseOrderPage id={PO} />
    </QueryClientProvider>,
  );
}

describe("a purchase order page", () => {
  it("shows who it is to, where it stands and how much has arrived, in words", async () => {
    mount();
    expect(screen.getByRole("status", { name: "Loading the order" })).toBeInTheDocument();
    expect(await screen.findByRole("heading", { name: "Order PO-A" })).toBeInTheDocument();
    const vendor = screen.getByRole("link", { name: "Acme Supplies" });
    expect(vendor).toHaveAttribute("href", `/app/tools/vendors/${ACME}`);
    expect(screen.getByText("Part received")).toBeInTheDocument();
    expect(screen.getByText("Some of the goods have arrived.")).toBeInTheDocument();
    expect(screen.getByText("1 of 2 lines received · Part billed")).toBeInTheDocument();
    const summary = within(screen.getByRole("region", { name: "Order summary" }));
    expect(summary.getByText("239.4568")).toBeInTheDocument();
    expect(document.body.textContent).not.toMatch(/11111111|aaaaaaaa|l-1|r-1/);
  });

  it("names an order with no reference by its vendor", async () => {
    header = () => page([order("DRAFT", { po_ref: null })]);
    mount();
    expect(
      await screen.findByRole("heading", { name: "Order to Acme Supplies" }),
    ).toBeInTheDocument();
  });

  it("lists each line with ordered, received, returned, billed and cancelled quantities", async () => {
    mount();
    const lines = await screen.findByRole("list", { name: "Order lines" });
    const [widgets, install] = within(lines).getAllByRole("listitem");
    const first = within(widgets!);
    expect(first.getByText("Widgets")).toBeInTheDocument();
    expect(first.getByText("Goods · EA · Tracked in stock")).toBeInTheDocument();
    for (const [label, value] of [
      ["Ordered", "10"],
      ["Received", "10"],
      ["Returned", "0"],
      ["Billed", "4"],
      ["Cancelled", "0"],
    ] as const) {
      expect(first.getByText(label).nextElementSibling).toHaveTextContent(value);
    }
    // A unit price keeps every digit; the amount is money to four places.
    expect(first.getByText("12.34567891")).toBeInTheDocument();
    expect(first.getByText("123.4568")).toBeInTheDocument();
    const second = within(install!);
    expect(second.getByText("Service · 6100 Office supplies")).toBeInTheDocument();
    expect(second.getByText("Ordered").nextElementSibling).toHaveTextContent("5.5");
    expect(second.getByText("Returned").nextElementSibling).toHaveTextContent("1");
    expect(second.getByText("Cancelled").nextElementSibling).toHaveTextContent("1");
    expect(second.getByText("2.00")).toBeInTheDocument();
    expect(screen.getByText("Order total").nextElementSibling).toHaveTextContent("239.4568 EUR");
  });

  it("stacks each line into one block until the order's own width fits the columns", async () => {
    mount();
    const lines = await screen.findByRole("list", { name: "Order lines" });
    // The width that counts is the page's, not the viewport's: the sidebar
    // takes 264px from it on a tablet.
    expect(lines.closest(".\\@container")).not.toBeNull();
    for (const line of within(lines).getAllByRole("listitem")) {
      expect(line.className).toContain("grid-cols-1");
      expect(line.className).toContain("@3xl:grid-cols-12");
    }
    // Under the column headings the labels are announced, not shown twice.
    const label = within(lines).getAllByText("Ordered")[0]!;
    expect(label.className).toContain("@3xl:sr-only");
    // Numbers are right-aligned with tabular numerals.
    expect(label.nextElementSibling!.className).toContain("tabular-nums");
  });

  it("shows receipts and returns with whether they were put into stock", async () => {
    mount();
    const list = await screen.findByRole("list", { name: "Receipts" });
    const [stocked, unstocked, returned] = within(list).getAllByRole("listitem");
    expect(within(stocked!).getByText("Goods received · GRN-1")).toBeInTheDocument();
    expect(within(stocked!).getByText("In stock")).toBeInTheDocument();
    expect(within(stocked!).getByText(/Jun 15, 2026/)).toBeInTheDocument();
    expect(within(unstocked!).getByText("Not put into stock")).toBeInTheDocument();
    expect(within(returned!).getByText("Goods returned · RET-1")).toBeInTheDocument();
    expect(within(returned!).getByText("Returned to the vendor")).toBeInTheDocument();
  });

  it("says a receipt waiting on a tolerance decision is not in stock", async () => {
    receipts = [receipt({ lifecycle: "PENDING_TOLERANCE", stocked: false })];
    mount();
    expect(
      await screen.findByText("Waiting for a decision on the extra quantity"),
    ).toBeInTheDocument();
    expect(screen.queryByText("In stock")).toBeNull();
  });

  it("does not claim stock for a receipt of services only", async () => {
    receipts = [
      receipt({
        goods_line_count: 0,
        stocked: true,
        stock_movement_count: 0,
        receipt_ref: "ACC-1",
      }),
    ];
    mount();
    expect(await screen.findByText("Service accepted · ACC-1")).toBeInTheDocument();
    expect(screen.getByText("Recorded")).toBeInTheDocument();
    expect(screen.queryByText("Not put into stock")).toBeNull();
    expect(screen.queryByRole("button", { name: "Put into stock" })).toBeNull();
  });

  it("does not call goods that are not stock items in stock", async () => {
    receipts = [receipt({ stocked: true, stock_movement_count: 0, receipt_ref: "CBL-1" })];
    mount();
    expect(await screen.findByText("Booked, not in stock")).toBeInTheDocument();
    expect(screen.queryByText("In stock")).toBeNull();
  });

  it("says nothing has been received yet in one sentence", async () => {
    receipts = [];
    mount();
    expect(
      await screen.findByText("Nothing has been received against this order yet."),
    ).toBeInTheDocument();
  });

  it("shows the history in words", async () => {
    mount();
    const history = await screen.findByRole("list", { name: "History" });
    const items = within(history).getAllByRole("listitem");
    expect(items.map((i) => i.textContent?.split(/Jun|·/)[0]?.trim())).toEqual([
      "Created",
      "Submitted for approval",
      "Approved",
    ]);
  });

  it("explains a missing order and offers the way back", async () => {
    header = () => page([]);
    mount();
    expect(await screen.findByText(/This order could not be found/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Go to purchases" })).toBeInTheDocument();
  });

  it("shows an inline error for the order with a way to try again", async () => {
    let fail = true;
    header = () =>
      fail
        ? json({ error: { message: "Purchasing is unavailable." } }, 500)
        : page([order("DRAFT")]);
    const user = userEvent.setup();
    mount();
    const alert = await screen.findByRole("alert");
    fail = false;
    await user.click(within(alert).getByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("heading", { name: "Order PO-A" })).toBeInTheDocument();
  });

  it("keeps the rest of the page when only the lines fail to load", async () => {
    let fail = true;
    linesReply = () =>
      fail ? json({ error: { message: "Lines unavailable." } }, 500) : page(LINES);
    const user = userEvent.setup();
    mount();
    await screen.findByRole("heading", { name: "Order PO-A" });
    const alert = await screen.findByRole("alert");
    expect(screen.getByRole("list", { name: "Receipts" })).toBeInTheDocument();
    fail = false;
    await user.click(within(alert).getByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("list", { name: "Order lines" })).toBeInTheDocument();
  });
});

describe("what a person can do to an order", () => {
  const buttons = () =>
    screen
      .queryAllByRole("button")
      .map((b) => b.textContent)
      .filter((t) =>
        [
          "Submit for approval",
          "Submit again",
          "Approve",
          "Reject",
          "Receive goods",
          "Return goods",
          "Cancel order",
        ].includes(t ?? ""),
      );

  it.each([
    ["DRAFT", ["Submit for approval", "Cancel order"]],
    ["SUBMITTED", ["Approve", "Reject", "Cancel order"]],
    ["REJECTED", ["Submit again"]],
    ["APPROVED", ["Receive goods", "Cancel order"]],
    ["PARTIALLY_RECEIVED", ["Receive goods", "Return goods", "Cancel order"]],
    ["RECEIVED", ["Return goods"]],
    ["CLOSED", []],
    ["CANCELLED", []],
  ] as const)("offers the right actions for a %s order", async (lifecycle, expected) => {
    header = () => page([order(lifecycle)]);
    receipts = [receipt({})];
    mount();
    await screen.findByRole("heading", { name: "Order PO-A" });
    await screen.findByRole("list", { name: "Receipts" });
    expect(buttons()).toEqual(expected);
  });

  it("offers no return while a posted receipt is not in stock, and says why", async () => {
    header = () => page([order("PARTIALLY_RECEIVED")]);
    // The default receipts hold GRN-2, which was posted but never put into stock.
    mount();
    await screen.findByRole("heading", { name: "Order PO-A" });
    await screen.findByRole("list", { name: "Receipts" });
    expect(buttons()).toEqual(["Receive goods", "Cancel order"]);
    expect(
      screen.getByText(
        "A receipt below is not in stock yet. Put it into stock before returning goods.",
      ),
    ).toBeInTheDocument();
  });

  it("submits a draft for approval and shows its new status", async () => {
    let current: PoLifecycle = "DRAFT";
    header = () => page([order(current)]);
    commandReply = () => {
      current = "SUBMITTED";
      return succeeded();
    };
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("button", { name: "Submit for approval" }));
    await waitFor(() => expect(commandsOf("procurement.po.submit")).toHaveLength(1));
    expect(commandsOf("procurement.po.submit")[0]!.payload).toEqual({ po_id: PO });
    expect(await screen.findByText("Waiting for approval")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Submit for approval" })).toBeNull();
  });

  it("says a refusal to submit in words, with the page left as it was", async () => {
    header = () => page([order("DRAFT")]);
    commandReply = () => refused("command:submit_requires_draft:APPROVED");
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("button", { name: "Submit for approval" }));
    expect(
      await screen.findByText(/Only a draft or a rejected order can be submitted/),
    ).toBeInTheDocument();
    expect(document.body.textContent).not.toMatch(/submit_requires_draft/);
    expect(screen.getByRole("button", { name: "Submit for approval" })).toBeEnabled();
  });

  it("approves a submitted order", async () => {
    header = () => page([order("SUBMITTED")]);
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("button", { name: "Approve" }));
    await waitFor(() => expect(commandsOf("procurement.po.decide")).toHaveLength(1));
    expect(commandsOf("procurement.po.decide")[0]!.payload).toEqual({
      po_id: PO,
      decision: "APPROVE",
      reason: null,
    });
  });

  it("tells the person who submitted it that someone else has to approve", async () => {
    header = () => page([order("SUBMITTED")]);
    commandReply = () => refused("command:self_approval");
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("button", { name: "Approve" }));
    expect(await screen.findByText(/someone else has to approve/)).toBeInTheDocument();
  });

  it("rejects with an optional reason", async () => {
    header = () => page([order("SUBMITTED")]);
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("button", { name: "Reject" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByRole("heading", { name: "Reject order PO-A?" })).toBeInTheDocument();
    await user.type(within(dialog).getByLabelText(/^Reason/), "Price too high");
    await user.click(within(dialog).getByRole("button", { name: "Reject order" }));
    await waitFor(() => expect(commandsOf("procurement.po.decide")).toHaveLength(1));
    expect(commandsOf("procurement.po.decide")[0]!.payload).toEqual({
      po_id: PO,
      decision: "REJECT",
      reason: "Price too high",
    });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });
});

describe("receiving, returning and putting goods into stock", () => {
  it("offers one primary action: receive goods on an approved order", async () => {
    header = () => page([order("APPROVED")]);
    mount();
    await screen.findByRole("heading", { name: "Order PO-A" });
    const receive = screen.getByRole("button", { name: "Receive goods" });
    expect(receive.className).toContain("bg-accent");
    // Returning goods and cancelling are secondary, in danger text.
    for (const name of ["Cancel order"]) {
      expect(screen.getByRole("button", { name }).className).not.toContain("bg-accent");
    }
  });

  it("hides Receive goods when nothing is left on order and Return goods when nothing is held unbilled", async () => {
    header = () => page([order("PARTIALLY_RECEIVED")]);
    linesReply = () =>
      page([
        { ...LINES[0], outstanding: "0", net_received: "4", billed_qty: "4" },
        { ...LINES[1], outstanding: "0", net_received: "0", received_qty: "0" },
      ]);
    mount();
    await screen.findByRole("heading", { name: "Order PO-A" });
    await screen.findByRole("list", { name: "Order lines" });
    expect(screen.queryByRole("button", { name: "Receive goods" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Return goods" })).toBeNull();
  });

  it("receives the goods, closes the dialog and says what was recorded on the page", async () => {
    header = () => page([order("PARTIALLY_RECEIVED")]);
    commandReply = () =>
      json({
        receipt: {
          state: "SUCCEEDED",
          result: {
            receipt: { lifecycle: "POSTED" },
            processed: true,
            stocked: false,
            deduplicated: false,
            conflict: false,
          },
        },
        effects: [],
      });
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("button", { name: "Receive goods" }));
    const dialog = await screen.findByRole("dialog", { name: "Receive goods" });
    await user.type(within(dialog).getByLabelText(/Delivery note reference/), "GRN-77");
    await user.click(within(dialog).getByRole("button", { name: "Receive goods" }));
    await waitFor(() => expect(commandsOf("procurement.receipt.receive")).toHaveLength(1));
    expect(commandsOf("procurement.receipt.receive")[0]?.payload).toMatchObject({
      po_id: PO,
      doc_kind: "RECEIPT",
      receipt_ref: "GRN-77",
      lines: [{ po_line_id: "l-2", quantity: "3.5" }],
      warehouse_id: null,
      grni_account_number: "2999",
    });
    expect(await screen.findByText("Received GRN-77: 1 line booked.")).toBeInTheDocument();
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("returns goods only after the confirm step, and says what was recorded", async () => {
    header = () => page([order("PARTIALLY_RECEIVED")]);
    receipts = [receipt({})];
    commandReply = () =>
      json({
        receipt: {
          state: "SUCCEEDED",
          result: {
            receipt: { lifecycle: "POSTED" },
            processed: true,
            stocked: true,
            deduplicated: false,
            conflict: false,
          },
        },
        effects: [],
      });
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("button", { name: "Return goods" }));
    const dialog = await screen.findByRole("dialog", { name: "Return goods" });
    await user.type(within(dialog).getByLabelText(/Return note reference/), "RET-9");
    await user.type(within(dialog).getByLabelText(/^Widgets/), "2");
    await user.click(within(dialog).getByRole("button", { name: "Review return" }));
    expect(commandsOf("procurement.receipt.receive")).toHaveLength(0);
    const confirm = await screen.findByRole("dialog", { name: "Return goods on order PO-A?" });
    await user.click(within(confirm).getByRole("button", { name: "Return goods" }));
    await waitFor(() => expect(commandsOf("procurement.receipt.receive")).toHaveLength(1));
    expect(commandsOf("procurement.receipt.receive")[0]?.payload).toMatchObject({
      doc_kind: "RETURN",
      receipt_ref: "RET-9",
      lines: [{ po_line_id: "l-1", quantity: "2" }],
    });
    expect(await screen.findByText("Returned RET-9: 1 line out of stock.")).toBeInTheDocument();
  });

  it("offers Put into stock only on a posted receipt that was not processed", async () => {
    mount();
    const list = await screen.findByRole("list", { name: "Receipts" });
    const [stocked, unstocked, returned] = within(list).getAllByRole("listitem");
    expect(within(stocked!).queryByRole("button")).toBeNull();
    expect(within(returned!).queryByRole("button")).toBeNull();
    expect(
      await within(unstocked!).findByRole("button", { name: "Put into stock" }),
    ).toBeInTheDocument();
  });

  it("puts an approved receipt into stock from its row and says what was recorded", async () => {
    commandReply = () => succeeded();
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("button", { name: "Put into stock" }));
    const dialog = await screen.findByRole("dialog", { name: "Put into stock" });
    await waitFor(() => expect(within(dialog).getAllByText("4.0000")).toHaveLength(2));
    await user.click(within(dialog).getByRole("button", { name: "Put into stock" }));
    await waitFor(() => expect(commandsOf("procurement.match.receive")).toHaveLength(1));
    expect(commandsOf("procurement.match.receive")[0]?.payload).toMatchObject({
      receipt_id: "r-2",
      lines: [],
      accrue_only: ["rl-1"],
      offset_account_number: "2999",
    });
    expect(await screen.findByText("GRN-2: 1 line booked.")).toBeInTheDocument();
  });
});

describe("cancelling an order", () => {
  it("asks first, names the order and says what cannot be undone, and keeps it on Keep order", async () => {
    header = () => page([order("APPROVED")]);
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("button", { name: "Cancel order" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByRole("heading", { name: "Cancel order PO-A?" })).toBeInTheDocument();
    expect(within(dialog).getByText("You cannot undo this.")).toBeInTheDocument();
    expect(
      within(dialog).getByText(/cannot be reopened. Nothing has been received/),
    ).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Keep order" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(commandsOf("procurement.po.cancel")).toHaveLength(0);
  });

  it("says a part-received order keeps what arrived", async () => {
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("button", { name: "Cancel order" }));
    const dialog = await screen.findByRole("dialog");
    expect(
      within(dialog).getByText(/What has already been received stays received/),
    ).toBeInTheDocument();
  });

  it("cancels everything still to arrive, once, and closes", async () => {
    let current: PoLifecycle = "APPROVED";
    header = () => page([order(current)]);
    commandReply = () => {
      current = "CANCELLED";
      return succeeded();
    };
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("button", { name: "Cancel order" }));
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Cancel order" }));
    await waitFor(() => expect(commandsOf("procurement.po.cancel")).toHaveLength(1));
    expect(commandsOf("procurement.po.cancel")[0]!.payload).toEqual({
      po_id: PO,
      lines: [],
      reason: null,
    });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(await screen.findByText("This order was cancelled.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Cancel order" })).toBeNull();
  });

  it("says a refusal in words inside the dialog and leaves it open", async () => {
    header = () => page([order("APPROVED")]);
    commandReply = () => refused("command:cancel_not_permitted:CLOSED");
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("button", { name: "Cancel order" }));
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Cancel order" }));
    expect(await within(dialog).findByText(/can no longer be cancelled/)).toBeInTheDocument();
    expect(screen.getByRole("dialog")).toBeInTheDocument();
  });
});

describe("bills, matches and the tie-out on an order page", () => {
  it("lists the bills matched to the order, each linked, with where its match stands", async () => {
    matches = [
      MATCH,
      {
        ...MATCH,
        match_id: "m-2",
        bill_id: "b-2",
        vendor_reference: "INV-78",
        status: "PENDING_TOLERANCE",
        breach_count: 1,
        line_count: 2,
      },
    ];
    mount();
    const list = await screen.findByRole("list", { name: "Matches" });
    const [applied, waiting] = within(list).getAllByRole("listitem");
    expect(within(applied!).getByRole("link", { name: "Bill INV-77" })).toHaveAttribute(
      "href",
      "/app/money/bills/b-1",
    );
    expect(within(applied!).getByText("Matched")).toBeInTheDocument();
    expect(within(waiting!).getByText("Waiting for a decision")).toBeInTheDocument();
    expect(
      within(waiting!).getByText(/2 lines checked, 1 outside the tolerance/),
    ).toBeInTheDocument();
    expect(document.body.textContent).not.toMatch(/m-1|m-2|b-1|b-2/);
  });

  it("says no bill has been matched when there is none", async () => {
    mount();
    expect(
      await screen.findByText("No bill has been matched to this order yet."),
    ).toBeInTheDocument();
  });

  it("shows the tie-out and says the ledger agrees", async () => {
    mount();
    const section = within(
      await screen.findByRole("region", { name: "Goods received not invoiced" }),
    );
    expect(
      await section.findByText("The ledger agrees with what was received and billed."),
    ).toBeInTheDocument();
    expect(section.getByText("Received").nextElementSibling).toHaveTextContent("123.4568");
    expect(section.getByText("Billed").nextElementSibling).toHaveTextContent("50.0000");
    expect(section.getByText("In the ledger").nextElementSibling).toHaveTextContent("73.4568");
  });

  it("says by how much the ledger is off when it does not agree", async () => {
    tieOutReply = () => ok({ ...TIE_OUT, gl_grni_balance: "70.0000", agrees: false });
    mount();
    expect(
      await screen.findByText(
        /The ledger does not agree with what was received and billed: it differs by -3\.4568/,
      ),
    ).toBeInTheDocument();
  });

  it("says there is nothing to tie out when no account is set for it", async () => {
    const original = DEFAULTS.accounts.grni;
    DEFAULTS.accounts.grni = null as unknown as typeof original;
    try {
      mount();
      expect(
        await screen.findByText(/No goods received not invoiced account is set for this book/),
      ).toBeInTheDocument();
    } finally {
      DEFAULTS.accounts.grni = original;
    }
  });

  it("keeps the rest of the page when only the tie-out fails, and offers a retry", async () => {
    let fail = true;
    tieOutReply = () =>
      fail ? json({ error: { message: "Tie-out unavailable." } }, 500) : ok(TIE_OUT);
    const user = userEvent.setup();
    mount();
    await screen.findByRole("heading", { name: "Order PO-A" });
    const section = within(
      await screen.findByRole("region", { name: "Goods received not invoiced" }),
    );
    const alert = await section.findByRole("alert");
    fail = false;
    await user.click(within(alert).getByRole("button", { name: "Try again" }));
    expect(
      await section.findByText("The ledger agrees with what was received and billed."),
    ).toBeInTheDocument();
  });

  it("offers Enter a bill when goods are received and not billed, and opens the bill from the order", async () => {
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("button", { name: "Enter a bill" }));
    expect(window.location.pathname + window.location.search).toBe(`/app/money/bills/new?po=${PO}`);
  });

  it("does not offer Enter a bill for an order with nothing received", async () => {
    header = () => page([order("APPROVED")]);
    linesReply = () => page([]);
    mount();
    await screen.findByRole("heading", { name: "Order PO-A" });
    expect(screen.queryByRole("button", { name: "Enter a bill" })).toBeNull();
  });
});
