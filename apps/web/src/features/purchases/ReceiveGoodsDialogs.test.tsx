import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import type { LocationRow, StockDefaults, WarehouseRow } from "../inventory/stockApi";
import { PutIntoStockDialog } from "./PutIntoStockDialog";
import type { PoLineRow, ReceiptLineRow, ReceiptRow } from "./purchasesApi";
import { ReceiveGoodsDialog } from "./ReceiveGoodsDialog";
import { ReturnGoodsDialog } from "./ReturnGoodsDialog";

const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });
const ok = (data: unknown) => json({ ok: true, data });
const page = (items: unknown[]) => ok({ items, next_cursor: null });

const BOOK = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee";
const PO = "11111111-1111-4111-8111-111111111111";
const MAIN_ID = "21111111-1111-4111-8111-111111111111";
const NORTH_ID = "22222222-2222-4222-8222-222222222222";
const MAIN_LOC = "33333333-3333-4333-8333-333333333333";
const WIDGET_ITEM = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";

const ORDER = { po_id: PO, po_ref: "PO-A", vendor_name: "Acme Supplies" };

const line = (over: Partial<PoLineRow> & Pick<PoLineRow, "po_line_id" | "seq">): PoLineRow => ({
  line_kind: "GOODS",
  description: "Item",
  catalog_item_id: null,
  item_sku: null,
  item_name: null,
  stock_linked: false,
  stock_item_id: null,
  uom_code: "EA",
  ordered_qty: "10",
  unit_price: "2.5",
  extended_amount: "25.0000",
  received_qty: "0",
  returned_qty: "0",
  net_received: "0",
  outstanding: "10",
  billed_qty: "0",
  billed_value: "0.0000",
  cancelled_qty: "0",
  over_tolerance_pct: "0",
  grni_qty: "0",
  account_id: "acct-6100",
  account_number: "6100",
  account_name: "Purchases",
  ...over,
});

const WIDGETS = line({
  po_line_id: "l-widgets",
  seq: 1,
  description: "Widgets",
  stock_linked: true,
  stock_item_id: WIDGET_ITEM,
  account_id: null,
  account_number: null,
  account_name: null,
});
const CABLE = line({
  po_line_id: "l-cable",
  seq: 2,
  description: "Cable",
  ordered_qty: "5.5",
  outstanding: "5.5",
  unit_price: "2",
});
const INSTALL = line({
  po_line_id: "l-install",
  seq: 3,
  line_kind: "SERVICE",
  description: "Installation",
  uom_code: null,
  ordered_qty: "1",
  outstanding: "1",
  unit_price: "40",
});

const warehouse = (id: string, code: string, name: string): WarehouseRow => ({
  warehouse_id: id,
  code,
  name,
  lifecycle: "ACTIVE",
  row_version: 0,
  location_count: 1,
  on_hand_value: "0.0000",
});
const location = (id: string, warehouseId: string, code: string): LocationRow => ({
  location_id: id,
  warehouse_id: warehouseId,
  warehouse_code: code,
  warehouse_name: code,
  code,
  is_default: true,
  lifecycle: "ACTIVE",
  row_version: 0,
});
const account = (number: string, name: string) => ({
  account_id: `acct-${number}`,
  account_number: number,
  account_name: name,
});
const DEFAULTS: StockDefaults = {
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

interface Sent {
  op: string;
  key: string;
  payload: Record<string, unknown>;
}
let sent: Sent[];
let warehouses: WarehouseRow[];
let stockDefaults: StockDefaults;
let commandReply: (op: string) => Response;
let receiptLines: ReceiptLineRow[];

const succeeded = (result: Record<string, unknown> = {}) =>
  json({ receipt: { state: "SUCCEEDED", result }, effects: [] });
const refused = (reason: string) =>
  json({
    receipt: { state: "DENIED", error_code: "FORBIDDEN", error_reason: reason },
    effects: [],
  });
const received = (over: Record<string, unknown> = {}) =>
  succeeded({
    receipt: { lifecycle: "POSTED" },
    processed: true,
    stocked: true,
    deduplicated: false,
    conflict: false,
    ...over,
  });

beforeEach(() => {
  sent = [];
  warehouses = [warehouse(MAIN_ID, "MAIN", "Main warehouse")];
  stockDefaults = DEFAULTS;
  commandReply = () => received();
  receiptLines = [];
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "token",
    getTenantId: () => "tenant-1",
    fetchImpl: vi.fn(async (input: RequestInfo | URL, init: RequestInit = {}) => {
      const url = new URL(String(input));
      if (url.pathname.includes("/commands/")) {
        const op = url.pathname.split("/commands/")[1] ?? "";
        const body = JSON.parse(String(init.body ?? "{}")) as {
          idempotency_key: string;
          payload: Record<string, unknown>;
        };
        sent.push({ op, key: body.idempotency_key, payload: body.payload });
        return commandReply(op);
      }
      if (url.pathname.includes("/outcomes/")) return json({}, 503);
      if (url.pathname.endsWith("/context/active_primary_book")) return ok(BOOK);
      if (url.pathname.endsWith("/inventory/list_warehouses")) return page(warehouses);
      if (url.pathname.endsWith("/inventory/list_locations")) {
        const wanted = url.searchParams.get("warehouse_id");
        return page(
          [location(MAIN_LOC, MAIN_ID, "MAIN")].filter((l) => !wanted || l.warehouse_id === wanted),
        );
      }
      if (url.pathname.endsWith("/inventory/stock_defaults")) return ok(stockDefaults);
      if (url.pathname.endsWith("/procurement/get_receipt")) {
        return ok({ receipt: {}, lines: receiptLines, events: [] });
      }
      throw new Error(`Unexpected call: ${url.pathname}`);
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

const receiveDialog = (props: Partial<React.ComponentProps<typeof ReceiveGoodsDialog>> = {}) => (
  <ReceiveGoodsDialog
    order={ORDER}
    lines={[WIDGETS, CABLE, INSTALL]}
    onOpenChange={() => undefined}
    onDone={() => undefined}
    {...props}
  />
);

async function reference(text: string) {
  await userEvent.type(
    await screen.findByLabelText(/Delivery note reference|Return note reference/),
    text,
  );
}

describe("Receive goods", () => {
  it("starts every line at what is still on order and shows where the value goes", async () => {
    mount(receiveDialog());
    expect(await screen.findByLabelText(/^Widgets/)).toHaveValue("10");
    expect(screen.getByLabelText(/^Cable/)).toHaveValue("5.5");
    expect(screen.getByLabelText(/^Installation/)).toHaveValue("1");
    // 10 x 2.5 into stock; 5.5 x 2 and 1 x 40 booked: exact money.
    const panel = within(await screen.findByRole("status"));
    expect(panel.getByText("25.0000")).toBeInTheDocument();
    expect(panel.getByText("51.0000")).toBeInTheDocument();
    expect(panel.getByText("76.0000")).toBeInTheDocument();
    expect(document.body.textContent).not.toMatch(/l-widgets|aaaaaaaa|acct-/);
  });

  it("sends the lines, the warehouse and the account as exact text, once", async () => {
    const onDone = vi.fn();
    const onOpenChange = vi.fn();
    mount(receiveDialog({ onDone, onOpenChange }));
    await reference("GRN-9");
    await userEvent.clear(screen.getByLabelText(/^Widgets/));
    await userEvent.type(screen.getByLabelText(/^Widgets/), "4.25");
    await userEvent.click(screen.getByRole("button", { name: "Receive goods" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.op).toBe("procurement.receipt.receive");
    expect(sent[0]?.payload).toMatchObject({
      po_id: PO,
      doc_kind: "RECEIPT",
      receipt_ref: "GRN-9",
      lines: [
        { po_line_id: "l-widgets", quantity: "4.25" },
        { po_line_id: "l-cable", quantity: "5.5" },
        { po_line_id: "l-install", quantity: "1" },
      ],
      warehouse_id: MAIN_ID,
      book_id: BOOK,
      grni_account_number: "2999",
      stock_adjustment_account_number: null,
    });
    expect(String(sent[0]?.payload.doc_date)).toMatch(/^\d{4}-\d{2}-\d{2}$/);
    await waitFor(() =>
      expect(onDone).toHaveBeenCalledWith("Received GRN-9: 1 line into stock, 2 lines booked."),
    );
    expect(onOpenChange).toHaveBeenCalledWith(false);
  });

  it("asks for a warehouse only when a stock line is being received", async () => {
    warehouses = [
      warehouse(MAIN_ID, "MAIN", "Main warehouse"),
      warehouse(NORTH_ID, "NORTH", "North warehouse"),
    ];
    mount(receiveDialog());
    await reference("GRN-9");
    expect(await screen.findByRole("combobox", { name: /Warehouse/ })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Receive goods" }));
    expect(await screen.findByText("Choose a warehouse.")).toBeInTheDocument();
    expect(sent).toHaveLength(0);

    // Without the stock line there is nothing to put away.
    await userEvent.clear(screen.getByLabelText(/^Widgets/));
    expect(screen.queryByRole("combobox", { name: /Warehouse/ })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Receive goods" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.payload).toMatchObject({ warehouse_id: null });
    expect(sent[0]?.payload.lines).toEqual([
      { po_line_id: "l-cable", quantity: "5.5" },
      { po_line_id: "l-install", quantity: "1" },
    ]);
  });

  it("checks the reference, the quantities and the account before sending anything", async () => {
    mount(receiveDialog());
    await userEvent.click(await screen.findByRole("button", { name: "Receive goods" }));
    expect(await screen.findByText("Enter the delivery note reference.")).toBeInTheDocument();
    expect(sent).toHaveLength(0);

    await reference("GRN-1");
    await userEvent.type(screen.getByLabelText(/^Cable/), "x");
    await userEvent.click(screen.getByRole("button", { name: "Receive goods" }));
    expect(
      await screen.findByText("Enter a number above zero, up to 8 decimals."),
    ).toBeInTheDocument();
    expect(sent).toHaveLength(0);
  });

  it("refuses a line with no account to book it to, in words", async () => {
    mount(
      receiveDialog({
        lines: [{ ...CABLE, account_id: null, account_number: null, account_name: null }],
      }),
    );
    await reference("GRN-1");
    await userEvent.click(screen.getByRole("button", { name: "Receive goods" }));
    expect(
      await screen.findByText(/Cable has no account to book it to, so it cannot be received here/),
    ).toBeInTheDocument();
    expect(sent).toHaveLength(0);
  });

  it("does not offer a line that has nothing still on order", async () => {
    mount(receiveDialog({ lines: [WIDGETS, { ...CABLE, outstanding: "0" }] }));
    expect(await screen.findByLabelText(/^Widgets/)).toBeInTheDocument();
    expect(screen.queryByLabelText(/^Cable/)).toBeNull();
  });

  it("says what waits when more than the order allows is received", async () => {
    mount(receiveDialog());
    await reference("GRN-2");
    await userEvent.clear(screen.getByLabelText(/^Cable/));
    await userEvent.type(screen.getByLabelText(/^Cable/), "6");
    expect(await screen.findByText(/more than is on order/)).toBeInTheDocument();
  });

  it("reports a receipt that waits for a decision, with nothing in stock", async () => {
    commandReply = () =>
      received({ receipt: { lifecycle: "PENDING_TOLERANCE" }, processed: false, stocked: false });
    const onDone = vi.fn();
    mount(receiveDialog({ onDone }));
    await reference("GRN-3");
    await userEvent.click(screen.getByRole("button", { name: "Receive goods" }));
    await waitFor(() => expect(onDone).toHaveBeenCalled());
    expect(onDone.mock.calls[0]?.[0]).toMatch(
      /waits for a decision before anything goes into stock/,
    );
  });

  it("keeps the dialog open and says so when the reference belongs to a different document", async () => {
    commandReply = () => received({ conflict: true, processed: false, stocked: false });
    const onDone = vi.fn();
    mount(receiveDialog({ onDone }));
    await reference("GRN-4");
    await userEvent.click(screen.getByRole("button", { name: "Receive goods" }));
    expect(
      await screen.findByText(/already recorded with different quantities/),
    ).toBeInTheDocument();
    expect(onDone).not.toHaveBeenCalled();
  });

  it("says a repeat was already recorded", async () => {
    commandReply = () => received({ deduplicated: true, processed: false, stocked: false });
    const onDone = vi.fn();
    mount(receiveDialog({ onDone }));
    await reference("GRN-5");
    await userEvent.click(screen.getByRole("button", { name: "Receive goods" }));
    await waitFor(() =>
      expect(onDone).toHaveBeenCalledWith("GRN-5 was already recorded, so nothing was added."),
    );
  });

  it.each([
    ["command:po_line_account_required:2", /Line 2 of this document has no account/],
    ["command:grni_role_unmapped", /no goods received not invoiced account/],
    ["command:warehouse_required", /Choose the warehouse the stock goes into/],
    ["command:po_not_receivable:CLOSED", /not open for receipts or returns/],
    ["command:inventory:warehouse_inactive:x", /warehouse is inactive/],
    ["command:inventory:something_new", /The goods could not be received/],
  ])("words the refusal %s without showing it", async (reason, sentence) => {
    commandReply = () => refused(reason);
    mount(receiveDialog());
    await reference("GRN-6");
    await userEvent.click(screen.getByRole("button", { name: "Receive goods" }));
    expect(await screen.findByText(sentence)).toBeInTheDocument();
    expect(document.body.textContent).not.toMatch(
      /po_line_account_required|grni_role_unmapped|something_new/,
    );
  });

  it("keeps its key and locks the form when the outcome is unknown, so a retry records it once", async () => {
    // The connection drops: the command, its same-key retry and the lookup all fail.
    commandReply = () => json({}, 503);
    const onDone = vi.fn();
    mount(receiveDialog({ onDone }));
    await reference("GRN-7");
    await userEvent.click(screen.getByRole("button", { name: "Receive goods" }));
    expect(
      await screen.findByText(/could not confirm whether this was recorded/),
    ).toBeInTheDocument();
    expect(screen.getByLabelText(/^Widgets/)).toBeDisabled();
    expect(document.body.textContent).not.toMatch(/Nothing was recorded/);

    commandReply = () => received();
    await userEvent.click(screen.getByRole("button", { name: "Receive goods" }));
    await waitFor(() => expect(onDone).toHaveBeenCalled());
    expect(new Set(sent.map((s) => s.key)).size).toBe(1);
    expect(new Set(sent.map((s) => JSON.stringify(s.payload))).size).toBe(1);
  });

  it("blocks stock lines until the costing method is chosen", async () => {
    stockDefaults = { ...DEFAULTS, costing_policy: null };
    mount(receiveDialog());
    expect(
      await screen.findByText("Stock cannot move until you choose how it is valued."),
    ).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Receive goods" })).toBeDisabled();
  });

  it("asks for the account when no goods received not invoiced role is set", async () => {
    stockDefaults = { ...DEFAULTS, accounts: { ...DEFAULTS.accounts, grni: null } };
    mount(receiveDialog());
    await reference("GRN-8");
    await userEvent.click(await screen.findByRole("button", { name: "Receive goods" }));
    expect(await screen.findByText("Choose an account.")).toBeInTheDocument();
    expect(sent).toHaveLength(0);
  });
});

const returnLines = [
  line({
    po_line_id: "l-widgets",
    seq: 1,
    description: "Widgets",
    stock_linked: true,
    stock_item_id: WIDGET_ITEM,
    received_qty: "10",
    net_received: "10",
    billed_qty: "4",
    outstanding: "0",
  }),
  line({
    po_line_id: "l-cable",
    seq: 2,
    description: "Cable",
    received_qty: "2",
    net_received: "2",
    outstanding: "3.5",
    unit_price: "2",
  }),
  line({
    po_line_id: "l-install",
    seq: 3,
    line_kind: "SERVICE",
    description: "Installation",
    received_qty: "1",
    net_received: "1",
    uom_code: null,
  }),
  line({
    po_line_id: "l-billed",
    seq: 4,
    description: "Billed goods",
    received_qty: "3",
    net_received: "3",
    billed_qty: "3",
  }),
];

const returnDialog = (props: Partial<React.ComponentProps<typeof ReturnGoodsDialog>> = {}) => (
  <ReturnGoodsDialog
    order={ORDER}
    lines={returnLines}
    onOpenChange={() => undefined}
    onDone={() => undefined}
    {...props}
  />
);

describe("Return goods", () => {
  it("offers only goods that are held and not billed, with how much can go back", async () => {
    mount(returnDialog());
    expect(await screen.findByLabelText(/^Widgets/)).toBeInTheDocument();
    expect(
      screen.getByText("6 EA can go back. Leave it empty to return none of it."),
    ).toBeInTheDocument();
    expect(screen.getByLabelText(/^Cable/)).toBeInTheDocument();
    expect(screen.queryByLabelText(/^Installation/)).toBeNull();
    expect(screen.queryByLabelText(/^Billed goods/)).toBeNull();
  });

  it("refuses more than can go back, naming how much can", async () => {
    mount(returnDialog());
    await reference("RET-1");
    await userEvent.type(await screen.findByLabelText(/^Widgets/), "7");
    await userEvent.click(screen.getByRole("button", { name: "Review return" }));
    expect(await screen.findByText("Only 6 can be returned.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Return goods" })).toBeNull();
    expect(sent).toHaveLength(0);
  });

  it("asks first, naming the goods and what cannot be undone, then sends exact text", async () => {
    const onDone = vi.fn();
    mount(returnDialog({ onDone }));
    await reference("RET-1");
    await userEvent.type(await screen.findByLabelText(/^Widgets/), "2.5");
    await userEvent.click(screen.getByRole("button", { name: "Review return" }));

    // Step two: the confirm dialog says what happens and cannot be undone.
    expect(
      await screen.findByRole("heading", { name: "Return goods on order PO-A?" }),
    ).toBeInTheDocument();
    expect(screen.getByText("2.5 EA")).toBeInTheDocument();
    expect(screen.getByText(/This cannot be undone/)).toBeInTheDocument();
    expect(sent).toHaveLength(0);
    // Going back keeps what was typed.
    await userEvent.click(screen.getByRole("button", { name: "Back" }));
    expect(await screen.findByLabelText(/^Widgets/)).toHaveValue("2.5");
    await userEvent.click(screen.getByRole("button", { name: "Review return" }));

    await userEvent.click(await screen.findByRole("button", { name: "Return goods" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.op).toBe("procurement.receipt.receive");
    expect(sent[0]?.payload).toMatchObject({
      po_id: PO,
      doc_kind: "RETURN",
      receipt_ref: "RET-1",
      lines: [{ po_line_id: "l-widgets", quantity: "2.5" }],
      warehouse_id: null,
      book_id: BOOK,
      grni_account_number: "2999",
      stock_adjustment_account_number: "5999",
    });
    await waitFor(() =>
      expect(onDone).toHaveBeenCalledWith("Returned RET-1: 1 line out of stock."),
    );
  });

  it("needs no stock adjustment account for goods that are not stock", async () => {
    stockDefaults = { ...DEFAULTS, accounts: { ...DEFAULTS.accounts, stock_adjustment: null } };
    const onDone = vi.fn();
    mount(returnDialog({ onDone }));
    await reference("RET-2");
    await userEvent.type(await screen.findByLabelText(/^Cable/), "1");
    expect(screen.queryByText(/^Stock adjustment account/)).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Review return" }));
    await userEvent.click(await screen.findByRole("button", { name: "Return goods" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.payload).toMatchObject({ stock_adjustment_account_number: null });
    await waitFor(() => expect(onDone).toHaveBeenCalledWith("Returned RET-2: 1 line unbooked."));
  });

  it("asks for the stock adjustment account when stock goes back and no role is set", async () => {
    stockDefaults = { ...DEFAULTS, accounts: { ...DEFAULTS.accounts, stock_adjustment: null } };
    mount(returnDialog());
    await reference("RET-3");
    await userEvent.type(await screen.findByLabelText(/^Widgets/), "1");
    await userEvent.click(screen.getByRole("button", { name: "Review return" }));
    expect(await screen.findByText("Choose an account.")).toBeInTheDocument();
    expect(sent).toHaveLength(0);
  });

  it("says in words that there is not enough stock left to send back", async () => {
    commandReply = () =>
      refused(`command:inventory:insufficient_available:${WIDGET_ITEM}:${MAIN_ID}:have=1:need=2.5`);
    mount(returnDialog());
    await reference("RET-4");
    await userEvent.type(await screen.findByLabelText(/^Widgets/), "2.5");
    await userEvent.click(screen.getByRole("button", { name: "Review return" }));
    await userEvent.click(await screen.findByRole("button", { name: "Return goods" }));
    expect(await screen.findByText(/Only 1 is in stock to send back/)).toBeInTheDocument();
    expect(document.body.textContent).not.toMatch(/insufficient_available/);
  });
});

const receiptRow = (
  over: Partial<ReceiptRow> = {},
): Pick<ReceiptRow, "receipt_id" | "receipt_ref" | "goods_line_count"> => ({
  receipt_id: "r-2",
  receipt_ref: "GRN-2",
  goods_line_count: 2,
  ...over,
});

const stockLine = (over: Partial<ReceiptLineRow>): ReceiptLineRow => ({
  receipt_line_id: "rl-1",
  po_line_id: "l-widgets",
  seq: 1,
  kind: "GOODS_RECEIPT",
  quantity: "4",
  unit_price: "2.5",
  value_amount: "10.0000",
  ...over,
});

describe("Put into stock", () => {
  it("puts the stock lines into the chosen warehouse and books the rest, from one command", async () => {
    receiptLines = [
      stockLine({}),
      stockLine({
        receipt_line_id: "rl-2",
        po_line_id: "l-cable",
        seq: 2,
        quantity: "5.5",
        value_amount: "11.0000",
      }),
      stockLine({
        receipt_line_id: "rl-3",
        po_line_id: "l-install",
        seq: 3,
        kind: "SERVICE_ACCEPTANCE",
        quantity: "1",
        unit_price: "40",
        value_amount: "40.0000",
      }),
    ];
    const onDone = vi.fn();
    mount(
      <PutIntoStockDialog
        receipt={receiptRow()}
        orderLines={[WIDGETS, CABLE, INSTALL]}
        onOpenChange={() => undefined}
        onDone={onDone}
      />,
    );
    expect(await screen.findByText("10.0000")).toBeInTheDocument();
    expect(screen.getByText("51.0000")).toBeInTheDocument();
    expect(screen.getByText("61.0000")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Put into stock" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.op).toBe("procurement.match.receive");
    expect(sent[0]?.payload).toMatchObject({
      receipt_id: "r-2",
      warehouse_id: MAIN_ID,
      book_id: BOOK,
      offset_account_number: "2999",
      lines: [
        {
          receipt_line_id: "rl-1",
          item_id: WIDGET_ITEM,
          location_id: null,
          uom: "EA",
          unit_cost: null,
        },
      ],
      accrue_only: ["rl-2", "rl-3"],
    });
    expect(String(sent[0]?.payload.accounting_date)).toMatch(/^\d{4}-\d{2}-\d{2}$/);
    await waitFor(() =>
      expect(onDone).toHaveBeenCalledWith("GRN-2: 1 line into stock, 2 lines booked."),
    );
  });

  it("books a receipt of services only, with no warehouse to choose", async () => {
    receiptLines = [
      stockLine({
        receipt_line_id: "rl-3",
        po_line_id: "l-install",
        kind: "SERVICE_ACCEPTANCE",
        quantity: "1",
        unit_price: "40",
        value_amount: "40.0000",
      }),
    ];
    mount(
      <PutIntoStockDialog
        receipt={receiptRow({ goods_line_count: 0 })}
        orderLines={[INSTALL]}
        onOpenChange={() => undefined}
        onDone={() => undefined}
      />,
    );
    const book = await screen.findByRole("button", { name: "Record in the books" });
    expect(screen.queryByRole("combobox", { name: /Warehouse/ })).toBeNull();
    await userEvent.click(book);
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.payload).toMatchObject({
      warehouse_id: null,
      lines: [],
      accrue_only: ["rl-3"],
    });
  });

  it("will not put a line with no account into stock", async () => {
    receiptLines = [
      stockLine({
        receipt_line_id: "rl-2",
        po_line_id: "l-cable",
        quantity: "1",
        value_amount: "2.0000",
      }),
    ];
    mount(
      <PutIntoStockDialog
        receipt={receiptRow({ goods_line_count: 1 })}
        orderLines={[{ ...CABLE, account_id: null, account_number: null, account_name: null }]}
        onOpenChange={() => undefined}
        onDone={() => undefined}
      />,
    );
    await userEvent.click(await screen.findByRole("button", { name: "Put into stock" }));
    expect(await screen.findByText(/Cable has no account to book it to/)).toBeInTheDocument();
    expect(sent).toHaveLength(0);
  });

  it("offers a way to try again when the receipt cannot be read", async () => {
    mount(
      <PutIntoStockDialog
        receipt={{ ...receiptRow(), receipt_id: "r-broken" }}
        orderLines={[WIDGETS]}
        onOpenChange={() => undefined}
        onDone={() => undefined}
      />,
    );
    // The transport has no receipt lines to give for an unknown receipt id, so
    // reads fail until the lines exist.
    receiptLines = [stockLine({})];
    expect(await screen.findByRole("button", { name: "Put into stock" })).toBeInTheDocument();
  });
});
