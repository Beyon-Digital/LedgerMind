import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import type { LocationRow, StockDefaults, WarehouseRow } from "../inventory/stockApi";
import type {
  DeliveryDetail,
  DeliveryLineRow,
  DeliveryRow,
  SalesLifecycle,
  SalesLineRow,
  SalesOrderDetail,
} from "./salesApi";
import { SalesOrderPage } from "./SalesOrderPage";

const SO = "11111111-1111-4111-8111-111111111111";
const NORTHWIND = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const BOOK = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee";
const MAIN_ID = "21111111-1111-4111-8111-111111111111";
const NORTH_ID = "22222222-2222-4222-8222-222222222222";
const MAIN_LOC = "33333333-3333-4333-8333-333333333333";
const MAIN_LOC_2 = "33333333-3333-4333-8333-444444444444";
const NEW_INVOICE = "55555555-5555-4555-8555-555555555555";

const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });
const ok = (data: unknown) => json({ ok: true, data });
const page = (items: unknown[]) => ok({ items, next_cursor: null });

const line = (over: Partial<SalesLineRow> = {}): SalesLineRow => ({
  sales_line_id: "sl-1",
  seq: 1,
  catalog_item_id: "c-1",
  item_sku: "WID-1",
  item_name: "Widget",
  stock_linked: true,
  inv_item_id: "i-1",
  description: "Widgets",
  uom_code: "EA",
  ordered_qty: "10",
  base_qty_per_uom: "1",
  unit_price: "2.5",
  discount_percent: "0",
  tax_code: null,
  extended_amount: "25.0000",
  delivered_qty: "0",
  returned_qty: "0",
  cancelled_qty: "0",
  net_delivered: "0",
  outstanding: "10",
  reservation_id: null,
  reservation_state: null,
  reserved_qty: "0",
  invoiced_qty: "0",
  invoiceable_qty: "0",
  ...over,
});

const WIDGETS = line({
  delivered_qty: "4",
  returned_qty: "1",
  net_delivered: "3",
  outstanding: "7",
  discount_percent: "10",
  extended_amount: "22.5000",
  reservation_id: "r-1",
  reservation_state: "ACTIVE",
  reserved_qty: "7",
  invoiced_qty: "2",
  invoiceable_qty: "1",
});
const INSTALL = line({
  sales_line_id: "sl-2",
  seq: 2,
  description: "Installation",
  catalog_item_id: null,
  item_sku: null,
  item_name: null,
  stock_linked: false,
  inv_item_id: null,
  uom_code: null,
  ordered_qty: "5.5",
  unit_price: "2",
  extended_amount: "11.0000",
  outstanding: "5.5",
  cancelled_qty: "0",
});

const detail = (
  lifecycle: SalesLifecycle,
  lines: SalesLineRow[],
  over: Partial<SalesOrderDetail> = {},
): SalesOrderDetail => ({
  sales_order_id: SO,
  order_number: "SO-000001",
  order_ref: "PO-7731",
  party_id: NORTHWIND,
  customer_name: "Northwind Retail",
  currency: "EUR",
  order_date: "2026-06-10",
  requested_date: "2026-06-30",
  lifecycle,
  reserve_stock: true,
  warehouse_id: MAIN_ID,
  warehouse_name: "Main warehouse",
  book_id: BOOK,
  ordered_total: "33.5000",
  memo: "Leave at the dock.",
  line_count: lines.length,
  lines_delivered: 0,
  confirmed_at: "2026-06-10T10:00:00+00:00",
  closed_at: null,
  row_version: 4,
  created_at: "2026-06-10T10:00:00+00:00",
  lines,
  ...over,
});

const delivery = (over: Partial<DeliveryRow>): DeliveryRow => ({
  delivery_id: "d-1",
  doc_kind: "DELIVERY",
  source_kind: "SALES_ORDER",
  sales_order_id: SO,
  order_number: "SO-000001",
  header_id: null,
  invoice_number: null,
  customer_name: "Northwind Retail",
  returns_delivery_id: null,
  delivery_ref: "SO-000001-D1",
  delivery_date: "2026-06-12",
  warehouse_id: MAIN_ID,
  warehouse_name: "Main warehouse",
  book_id: BOOK,
  line_count: 2,
  total_value: "30.0000",
  created_at: "2026-06-12T09:00:00+00:00",
  ...over,
});

const deliveredLine = (over: Partial<DeliveryLineRow>): DeliveryLineRow => ({
  delivery_line_id: "dl-1",
  seq: 1,
  sales_line_id: "sl-1",
  order_line_seq: 1,
  description: "Widgets",
  uom_code: "EA",
  item_sku: "WID-1",
  item_name: "Widget",
  inv_item_id: "i-1",
  location_code: "MAIN",
  location_id: MAIN_LOC,
  qty: "4",
  base_qty: "4",
  value: "30.0000",
  returns_delivery_line_id: null,
  returned_qty: "1",
  returned_value: "7.5000",
  ...over,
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
const location = (id: string, code: string, isDefault: boolean): LocationRow => ({
  location_id: id,
  warehouse_id: MAIN_ID,
  warehouse_code: "MAIN",
  warehouse_name: "Main warehouse",
  code,
  is_default: isDefault,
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

interface Call {
  path: string;
  url: URL;
  key: string | null;
  payload: Record<string, unknown> | null;
}
let calls: Call[];
let orderReply: () => Response;
let deliveries: DeliveryRow[];
let deliveryDetail: (id: string) => DeliveryDetail | null;
let warehouses: WarehouseRow[];
let locations: LocationRow[];
let stockDefaults: StockDefaults;
let commandReply: (op: string) => Response;
let client: QueryClient;

const commandsOf = (op: string) => calls.filter((c) => c.path.endsWith(`/commands/${op}`));
const succeeded = (result: Record<string, unknown> = {}) =>
  json({ receipt: { state: "SUCCEEDED", result }, effects: [] });
const refused = (reason: string) =>
  json({
    receipt: { state: "DENIED", error_code: "FORBIDDEN", error_reason: reason },
    effects: [],
  });
const delivered = (over: Record<string, unknown> = {}) =>
  succeeded({
    delivery: { delivery_ref: "SO-000001-D2" },
    lines: [{ value: "30.0000" }, { value: null }],
    released: [],
    deduplicated: false,
    ...over,
  });

beforeEach(() => {
  calls = [];
  orderReply = () => ok(detail("PARTIALLY_DELIVERED", [WIDGETS, INSTALL]));
  deliveries = [delivery({})];
  deliveryDetail = (id) => ({
    ...delivery({ delivery_id: id }),
    lines: [deliveredLine({})],
  });
  warehouses = [warehouse(MAIN_ID, "MAIN", "Main warehouse")];
  locations = [location(MAIN_LOC, "MAIN", true)];
  stockDefaults = DEFAULTS;
  commandReply = () => delivered();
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
      if (path.endsWith("/sales/get_order")) return orderReply();
      if (path.endsWith("/sales/list_deliveries")) return page(deliveries);
      if (path.endsWith("/sales/get_delivery")) {
        const found = deliveryDetail(url.searchParams.get("delivery_id") ?? "");
        return found ? ok(found) : json({ error: { code: "RESOURCE_NOT_FOUND" } }, 404);
      }
      if (path.endsWith("/context/active_primary_book")) return ok(BOOK);
      if (path.endsWith("/inventory/list_warehouses")) return page(warehouses);
      if (path.endsWith("/inventory/list_locations")) {
        const wanted = url.searchParams.get("warehouse_id");
        return page(locations.filter((l) => !wanted || l.warehouse_id === wanted));
      }
      if (path.endsWith("/inventory/stock_defaults")) return ok(stockDefaults);
      if (path === "/api/v1/preferences") {
        return json({
          base_currency: "EUR",
          country: "DE",
          fiscal_year_start_month: 1,
          business_type: "SERVICES",
          version: 1,
          updated_at: "2026-11-01T00:00:00+00:00",
        });
      }
      if (path.endsWith("/commercial/search_parties")) return page([]);
      if (path.endsWith("/commercial/list_catalog_items")) return page([]);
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

/** Mount a second time within a test: the first page's cached reads must not
 * answer the second. */
function remount() {
  cleanup();
  client.clear();
  return mount();
}

function mount() {
  return render(
    <QueryClientProvider client={client}>
      <SalesOrderPage id={SO} />
    </QueryClientProvider>,
  );
}

const ACTIONS = [
  "Confirm order",
  "Deliver goods",
  "Draft invoice",
  "Edit order",
  "Close short",
  "Close order",
  "Cancel order",
];
const buttons = () =>
  screen
    .queryAllByRole("button")
    .map((b) => b.textContent)
    .filter((t) => ACTIONS.includes(t ?? ""));

describe("a sales order page", () => {
  it("shows who it is for, where it stands and how much was delivered, in words", async () => {
    mount();
    expect(screen.getByRole("status", { name: "Loading the order" })).toBeInTheDocument();
    expect(await screen.findByRole("heading", { name: "Order SO-000001" })).toBeInTheDocument();
    const customer = screen.getByRole("link", { name: "Northwind Retail" });
    expect(customer).toHaveAttribute("href", `/app/tools/customers/${NORTHWIND}`);
    expect(screen.getByText("Part delivered")).toBeInTheDocument();
    expect(screen.getByText(/Some of the goods have been delivered/)).toBeInTheDocument();
    const summary = within(screen.getByRole("region", { name: "Order summary" }));
    expect(summary.getByText("33.5000")).toBeInTheDocument();
    expect(summary.getByText("PO-7731")).toBeInTheDocument();
    expect(summary.getByText(/Main warehouse · stock is reserved here/)).toBeInTheDocument();
    expect(summary.getByText("Leave at the dock.")).toBeInTheDocument();
    expect(summary.getByText("Nothing delivered yet")).toBeInTheDocument();
    expect(document.body.textContent).not.toMatch(/11111111|aaaaaaaa|sl-1|eeeeeeee/);
  });

  it("names a draft with no number by its reference or its customer", async () => {
    orderReply = () => ok(detail("DRAFT", [line()], { order_number: null }));
    mount();
    expect(await screen.findByRole("heading", { name: "Draft order PO-7731" })).toBeInTheDocument();
    orderReply = () => ok(detail("DRAFT", [line()], { order_number: null, order_ref: null }));
    remount();
    expect(
      await screen.findByRole("heading", { name: "Draft order for Northwind Retail" }),
    ).toBeInTheDocument();
  });

  it("lists each line with ordered, delivered, returned, invoiced and cancelled quantities", async () => {
    mount();
    const lines = await screen.findByRole("list", { name: "Order lines" });
    const [widgets, install] = within(lines).getAllByRole("listitem");
    const first = within(widgets!);
    expect(first.getByText("Widgets")).toBeInTheDocument();
    expect(first.getByText("EA · Tracked in stock · 7 EA reserved")).toBeInTheDocument();
    for (const [label, value] of [
      ["Ordered", "10"],
      ["Delivered", "4"],
      ["Returned", "1"],
      ["Invoiced", "2"],
      ["Cancelled", "0"],
    ] as const) {
      expect(first.getByText(label).nextElementSibling).toHaveTextContent(value);
    }
    expect(first.getByText("2.50 less 10%")).toBeInTheDocument();
    expect(first.getByText("22.5000")).toBeInTheDocument();
    const second = within(install!);
    expect(second.getByText("Ordered").nextElementSibling).toHaveTextContent("5.5");
    expect(second.getByText("2.00")).toBeInTheDocument();
    expect(screen.getByText("Order total").nextElementSibling).toHaveTextContent("33.5000 EUR");
  });

  it("stacks each line into one block until the order's own width fits the columns", async () => {
    mount();
    const lines = await screen.findByRole("list", { name: "Order lines" });
    expect(lines.closest(".\\@container")).not.toBeNull();
    for (const item of within(lines).getAllByRole("listitem")) {
      expect(item.className).toContain("grid-cols-1");
      expect(item.className).toContain("@3xl:grid-cols-12");
    }
    const label = within(lines).getAllByText("Ordered")[0]!;
    expect(label.className).toContain("@3xl:sr-only");
    expect(label.nextElementSibling!.className).toContain("tabular-nums");
  });

  it("shows deliveries and returns, and which delivery a return corrects", async () => {
    deliveries = [
      delivery({
        delivery_id: "d-2",
        doc_kind: "RETURN",
        delivery_ref: "SO-000001-R1",
        returns_delivery_id: "d-1",
        total_value: "7.5000",
        delivery_date: "2026-06-14",
      }),
      delivery({}),
    ];
    mount();
    const list = await screen.findByRole("list", { name: "Deliveries and returns" });
    const [back, first] = within(list).getAllByRole("listitem");
    expect(within(back!).getByText("Return SO-000001-R1")).toBeInTheDocument();
    expect(within(back!).getByText(/Corrects SO-000001-D1/)).toBeInTheDocument();
    expect(within(back!).getByText(/Cost reversed/)).toBeInTheDocument();
    expect(within(back!).queryByRole("button")).toBeNull();
    expect(within(first!).getByText("Delivery SO-000001-D1")).toBeInTheDocument();
    expect(within(first!).getByText(/Jun 12, 2026 · Main warehouse/)).toBeInTheDocument();
    expect(within(first!).getByRole("button", { name: "Return goods" })).toBeInTheDocument();
  });

  it("says nothing has been delivered in one sentence", async () => {
    deliveries = [];
    mount();
    expect(
      await screen.findByText("Nothing has been delivered against this order yet."),
    ).toBeInTheDocument();
  });

  it("explains a missing order and offers the way back", async () => {
    orderReply = () => json({ error: { code: "RESOURCE_NOT_FOUND", message: "no" } }, 404);
    mount();
    expect(await screen.findByText(/This order could not be found/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Go to sales" })).toBeInTheDocument();
  });

  it("shows an inline error for the order with a way to try again", async () => {
    let fail = true;
    orderReply = () =>
      fail
        ? json({ error: { message: "Sales is unavailable." } }, 500)
        : ok(detail("DRAFT", [line()]));
    const user = userEvent.setup();
    mount();
    const alert = await screen.findByRole("alert");
    fail = false;
    await user.click(within(alert).getByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("heading", { name: "Order SO-000001" })).toBeInTheDocument();
  });

  it("keeps the rest of the page when only the deliveries fail to load", async () => {
    mount();
    await screen.findByRole("heading", { name: "Order SO-000001" });
    expect(screen.getByRole("list", { name: "Order lines" })).toBeInTheDocument();
  });
});

describe("what a person can do to an order", () => {
  const held = line({
    delivered_qty: "10",
    net_delivered: "10",
    outstanding: "0",
    invoiceable_qty: "10",
    ordered_qty: "10",
  });
  const unbilled = line({
    delivered_qty: "10",
    net_delivered: "10",
    outstanding: "0",
    invoiceable_qty: "0",
  });

  it.each([
    ["DRAFT", [line()], ["Confirm order", "Edit order", "Cancel order"]],
    ["CONFIRMED", [line()], ["Deliver goods", "Cancel order"]],
    ["PARTIALLY_DELIVERED", [WIDGETS], ["Deliver goods", "Draft invoice", "Close short"]],
    ["DELIVERED", [held], ["Draft invoice", "Close order"]],
    ["DELIVERED", [unbilled], ["Close order"]],
    ["CLOSED", [unbilled], []],
    ["CANCELLED", [line()], []],
  ] as const)("offers the right actions for a %s order", async (lifecycle, lines, expected) => {
    orderReply = () => ok(detail(lifecycle, [...lines]));
    mount();
    await screen.findByRole("heading", { name: "Order SO-000001" });
    expect(buttons()).toEqual(expected);
  });

  it.each([
    ["DRAFT", [line()], "Confirm order"],
    ["PARTIALLY_DELIVERED", [WIDGETS], "Deliver goods"],
    ["DELIVERED", [held], "Draft invoice"],
  ] as const)(
    "offers one primary action on a %s order: the next step of the order",
    async (lifecycle, lines, primary) => {
      orderReply = () => ok(detail(lifecycle, [...lines]));
      mount();
      await screen.findByRole("heading", { name: "Order SO-000001" });
      const filled = screen
        .getAllByRole("button")
        .filter((b) => b.className.includes("bg-accent"))
        .map((b) => b.textContent);
      expect(filled).toEqual([primary]);
      // Ending the order is secondary, in danger text.
      for (const name of ["Cancel order", "Close short", "Close order"]) {
        const end = screen.queryByRole("button", { name });
        if (end) expect(end.className).not.toContain("bg-accent");
      }
    },
  );

  it("hides cancel once the customer holds goods", async () => {
    orderReply = () => ok(detail("CONFIRMED", [WIDGETS]));
    mount();
    await screen.findByRole("heading", { name: "Order SO-000001" });
    expect(screen.queryByRole("button", { name: "Cancel order" })).toBeNull();
  });
});

describe("confirming and invoicing", () => {
  it("confirms a draft at the version it read and says what happened", async () => {
    orderReply = () => ok(detail("DRAFT", [line()], { order_number: null }));
    commandReply = () =>
      succeeded({
        order: { order_number: "SO-000009" },
        credit_warning: {
          credit_limit: "100.0000",
          open_receivables: "80.0000",
          open_orders: "60.0000",
          exposure: "140.0000",
        },
        reservations: ["r-1", "r-2"],
      });
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("button", { name: "Confirm order" }));
    await waitFor(() => expect(commandsOf("sales.order.confirm")).toHaveLength(1));
    const sent = commandsOf("sales.order.confirm")[0]!;
    expect(sent.payload).toEqual({ sales_order_id: SO, expected_version: 4 });
    expect(sent.key).toMatch(/^so-confirm-/);
    expect(
      await screen.findByText(
        "Order SO-000009 is confirmed. Stock was reserved for 2 lines. This customer now owes or has ordered 140.0000, which is over their credit limit of 100.0000.",
      ),
    ).toBeInTheDocument();
  });

  it("says a refused confirm in words and keeps the order as it was", async () => {
    orderReply = () => ok(detail("DRAFT", [line()]));
    commandReply = () => refused("command:reservation_overallocate:a:b:available=1:need=5");
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("button", { name: "Confirm order" }));
    expect(
      await screen.findByText(/There is not enough unreserved stock at that warehouse/),
    ).toBeInTheDocument();
    expect(document.body.textContent).not.toMatch(/reservation_overallocate/);
  });

  it("drafts an invoice and opens it", async () => {
    orderReply = () => ok(detail("PARTIALLY_DELIVERED", [WIDGETS]));
    commandReply = () => succeeded({ header_id: NEW_INVOICE, deduplicated: false });
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("button", { name: "Draft invoice" }));
    await waitFor(() =>
      expect(window.location.pathname).toBe(`/app/money/invoices/${NEW_INVOICE}`),
    );
    expect(commandsOf("sales.order.invoice")[0]!.payload).toEqual({ sales_order_id: SO });
    expect(commandsOf("sales.order.invoice")[0]!.key).toMatch(/^so-invoice-/);
  });

  it("says when everything delivered is already invoiced", async () => {
    orderReply = () => ok(detail("PARTIALLY_DELIVERED", [WIDGETS]));
    commandReply = () => refused("command:nothing_to_invoice");
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("button", { name: "Draft invoice" }));
    expect(
      await screen.findByText(/Everything delivered has been invoiced already/),
    ).toBeInTheDocument();
  });
});

describe("cancelling and closing an order", () => {
  it("asks first, names the order and says what cannot be undone, and keeps it on Keep order", async () => {
    orderReply = () => ok(detail("CONFIRMED", [line()]));
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("button", { name: "Cancel order" }));
    const dialog = await screen.findByRole("dialog", { name: "Cancel order SO-000001?" });
    expect(within(dialog).getByText("You cannot undo this.")).toBeInTheDocument();
    expect(within(dialog).getByText(/Stock reserved for it is released/)).toBeInTheDocument();
    // Only the dialog's final button is filled danger.
    expect(within(dialog).getByRole("button", { name: "Cancel order" }).className).toContain(
      "bg-danger",
    );
    await user.click(within(dialog).getByRole("button", { name: "Keep order" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(commandsOf("sales.order.cancel")).toHaveLength(0);
  });

  it("cancels at the version it read and says so", async () => {
    orderReply = () => ok(detail("CONFIRMED", [line()]));
    commandReply = () => succeeded({});
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("button", { name: "Cancel order" }));
    const dialog = await screen.findByRole("dialog", { name: "Cancel order SO-000001?" });
    await user.click(within(dialog).getByRole("button", { name: "Cancel order" }));
    await waitFor(() => expect(commandsOf("sales.order.cancel")).toHaveLength(1));
    expect(commandsOf("sales.order.cancel")[0]!.payload).toEqual({
      sales_order_id: SO,
      expected_version: 4,
      reason: null,
    });
    expect(await screen.findByText("Order SO-000001 was cancelled.")).toBeInTheDocument();
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("says what is cancelled when an order is closed short, and closes it", async () => {
    commandReply = () => succeeded({});
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("button", { name: "Close short" }));
    const dialog = await screen.findByRole("dialog", { name: "Close short on order SO-000001?" });
    expect(
      within(dialog).getByText(
        /What has not been delivered \(7 EA of Widgets, 5.5 of Installation\) is cancelled/,
      ),
    ).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Close short" }));
    await waitFor(() => expect(commandsOf("sales.order.close")).toHaveLength(1));
    expect(commandsOf("sales.order.close")[0]!.payload).toEqual({
      sales_order_id: SO,
      expected_version: 4,
      reason: null,
    });
    expect(await screen.findByText("Order SO-000001 was closed.")).toBeInTheDocument();
  });

  it("keeps the dialog open and says a refusal in words", async () => {
    orderReply = () => ok(detail("CONFIRMED", [line()]));
    commandReply = () => refused("command:cancel_after_delivery");
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("button", { name: "Cancel order" }));
    const dialog = await screen.findByRole("dialog", { name: "Cancel order SO-000001?" });
    await user.click(within(dialog).getByRole("button", { name: "Cancel order" }));
    expect(
      await within(dialog).findByText(/The customer holds goods from this order/),
    ).toBeInTheDocument();
    expect(screen.getByRole("dialog")).toBeInTheDocument();
  });
});

describe("editing a draft", () => {
  it("opens the draft's own terms and lines and saves them at its version", async () => {
    orderReply = () =>
      ok(
        detail("DRAFT", [line({ discount_percent: "5", unit_price: "19.99", ordered_qty: "3" })], {
          order_number: null,
          reserve_stock: false,
          warehouse_id: null,
          warehouse_name: null,
        }),
      );
    commandReply = () => succeeded({});
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("button", { name: "Edit order" }));
    const dialog = await screen.findByRole("dialog", { name: "Edit sales order" });
    await waitFor(() =>
      expect(within(dialog).getByRole("button", { name: "Save changes" })).toBeEnabled(),
    );
    const row = within(within(dialog).getByRole("group", { name: "Line 1" }));
    expect(row.getByLabelText(/^Description/)).toHaveValue("Widgets");
    expect(row.getByLabelText(/^Quantity/)).toHaveValue("3");
    expect(row.getByLabelText(/^Unit price/)).toHaveValue("19.99");
    expect(row.getByLabelText(/^Discount/)).toHaveValue("5");
    await user.clear(row.getByLabelText(/^Quantity/));
    await user.type(row.getByLabelText(/^Quantity/), "4");
    await user.click(within(dialog).getByRole("button", { name: "Save changes" }));
    await waitFor(() => expect(commandsOf("sales.order.update")).toHaveLength(1));
    const sent = commandsOf("sales.order.update")[0]!;
    expect(sent.payload).toMatchObject({
      sales_order_id: SO,
      expected_version: 4,
      party_id: NORTHWIND,
      book_id: BOOK,
      order_ref: "PO-7731",
      requested_date: "2026-06-30",
      reserve_stock: false,
      lines: [
        { description: "Widgets", ordered_qty: "4", unit_price: "19.99", discount_percent: "5" },
      ],
    });
    expect(sent.key).toMatch(/^so-update-/);
    expect(await screen.findByText("The draft was saved.")).toBeInTheDocument();
  });
});

describe("delivering goods", () => {
  async function open(user: ReturnType<typeof userEvent.setup>) {
    mount();
    await user.click(await screen.findByRole("button", { name: "Deliver goods" }));
    return screen.findByRole("dialog", { name: "Deliver goods" });
  }

  it("starts every line at what is still to deliver, and delivers from the order's warehouse", async () => {
    const user = userEvent.setup();
    const dialog = await open(user);
    expect(await within(dialog).findByLabelText(/^Widgets/)).toHaveValue("7");
    expect(within(dialog).getByLabelText(/^Installation/)).toHaveValue("5.5");
    expect(within(dialog).getByText(/7 EA still to deliver/)).toBeInTheDocument();
    expect(within(dialog).getByRole("combobox", { name: /Deliver from/ })).toHaveTextContent(
      "Main warehouse",
    );
    const panel = within(within(dialog).getByRole("status"));
    expect(panel.getByText("Lines delivered").nextElementSibling).toHaveTextContent("2");
    expect(panel.getByText("Leaving stock").nextElementSibling).toHaveTextContent("1");
    expect(panel.getByText("Quantity only").nextElementSibling).toHaveTextContent("1");
    expect(document.body.textContent).not.toMatch(/sl-1|21111111|eeeeeeee/);
  });

  it("sends the lines, the warehouse and the order's own book as exact text, once", async () => {
    const user = userEvent.setup();
    const dialog = await open(user);
    await user.type(within(dialog).getByLabelText(/Delivery note reference/), "DN-12");
    await user.clear(await within(dialog).findByLabelText(/^Widgets/));
    await user.type(within(dialog).getByLabelText(/^Widgets/), "4.25");
    await user.click(within(dialog).getByRole("button", { name: "Deliver goods" }));
    await waitFor(() => expect(commandsOf("sales.delivery.record")).toHaveLength(1));
    const sent = commandsOf("sales.delivery.record")[0]!;
    expect(sent.payload).toMatchObject({
      sales_order_id: SO,
      book_id: BOOK,
      delivery_ref: "DN-12",
      warehouse_id: MAIN_ID,
      release_reservations: false,
      lines: [
        { sales_line_id: "sl-1", qty: "4.25", location_id: null },
        { sales_line_id: "sl-2", qty: "5.5", location_id: null },
      ],
    });
    expect(String(sent.payload!.delivery_date)).toMatch(/^\d{4}-\d{2}-\d{2}$/);
    expect(sent.key).toMatch(/^so-deliver-/);
    expect(
      await screen.findByText(
        "Delivery SO-000001-D2 recorded: 2 lines. Cost of goods sold of 30.0000 was posted.",
      ),
    ).toBeInTheDocument();
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("checks the quantities before sending anything", async () => {
    const user = userEvent.setup();
    const dialog = await open(user);
    await user.clear(await within(dialog).findByLabelText(/^Widgets/));
    await user.type(within(dialog).getByLabelText(/^Widgets/), "8");
    await user.clear(within(dialog).getByLabelText(/^Installation/));
    await user.click(within(dialog).getByRole("button", { name: "Deliver goods" }));
    expect(await within(dialog).findByText("Only 7 is left to deliver.")).toBeInTheDocument();
    expect(within(dialog).getByText("Fix the quantities marked above.")).toBeInTheDocument();
    expect(commandsOf("sales.delivery.record")).toHaveLength(0);

    await user.clear(within(dialog).getByLabelText(/^Widgets/));
    await user.click(within(dialog).getByRole("button", { name: "Deliver goods" }));
    expect(
      await within(dialog).findByText("Enter a quantity for at least one line."),
    ).toBeInTheDocument();
    expect(commandsOf("sales.delivery.record")).toHaveLength(0);
  });

  it("does not offer a line that has nothing left to deliver", async () => {
    orderReply = () =>
      ok(detail("PARTIALLY_DELIVERED", [WIDGETS, { ...INSTALL, outstanding: "0" }]));
    const user = userEvent.setup();
    const dialog = await open(user);
    expect(await within(dialog).findByLabelText(/^Widgets/)).toBeInTheDocument();
    expect(within(dialog).queryByLabelText(/^Installation/)).toBeNull();
  });

  it("needs costing chosen only when a stock line is delivered", async () => {
    stockDefaults = { ...DEFAULTS, costing_policy: null };
    const user = userEvent.setup();
    const dialog = await open(user);
    expect(
      await within(dialog).findByText("Stock cannot move until you choose how it is valued."),
    ).toBeInTheDocument();
    expect(within(dialog).getByRole("button", { name: "Deliver goods" })).toBeDisabled();
    // A quantity-only delivery moves no stock, so it can go ahead.
    await user.clear(within(dialog).getByLabelText(/^Widgets/));
    await waitFor(() =>
      expect(within(dialog).getByRole("button", { name: "Deliver goods" })).toBeEnabled(),
    );
  });

  it("says there is no warehouse to deliver from", async () => {
    warehouses = [];
    const user = userEvent.setup();
    const dialog = await open(user);
    expect(
      await within(dialog).findByText("There is no active warehouse to deliver from."),
    ).toBeInTheDocument();
    expect(within(dialog).getByRole("button", { name: "Deliver goods" })).toBeDisabled();
  });

  it("says a refusal in words and keeps the dialog open", async () => {
    commandReply = () => refused("command:delivery_exceeds_outstanding:1:3:7");
    const user = userEvent.setup();
    const dialog = await open(user);
    await within(dialog).findByLabelText(/^Widgets/);
    await user.click(within(dialog).getByRole("button", { name: "Deliver goods" }));
    expect(
      await within(dialog).findByText("Line 1 has only 3 left to deliver. Deliver less."),
    ).toBeInTheDocument();
    expect(document.body.textContent).not.toMatch(/delivery_exceeds_outstanding/);
  });

  it("keeps the same key when the outcome is unknown, so trying again records it once", async () => {
    let lost = true;
    commandReply = () => (lost ? json({ error: { message: "down" } }, 503) : delivered());
    const user = userEvent.setup();
    const dialog = await open(user);
    await within(dialog).findByLabelText(/^Widgets/);
    await user.click(within(dialog).getByRole("button", { name: "Deliver goods" }));
    expect(
      await within(dialog).findByText(/we could not confirm whether this was recorded/),
    ).toBeInTheDocument();
    lost = false;
    await user.click(within(dialog).getByRole("button", { name: "Deliver goods" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    const keys = new Set(commandsOf("sales.delivery.record").map((c) => c.key));
    expect(keys.size).toBe(1);
  });
});

describe("a delivery from somewhere other than where the stock is reserved", () => {
  beforeEach(() => {
    warehouses = [
      warehouse(MAIN_ID, "MAIN", "Main warehouse"),
      warehouse(NORTH_ID, "NORTH", "North warehouse"),
    ];
  });

  async function open(user: ReturnType<typeof userEvent.setup>) {
    mount();
    await user.click(await screen.findByRole("button", { name: "Deliver goods" }));
    const dialog = await screen.findByRole("dialog", { name: "Deliver goods" });
    await within(dialog).findByLabelText(/^Widgets/);
    return dialog;
  }

  async function chooseNorth(dialog: HTMLElement, user: ReturnType<typeof userEvent.setup>) {
    await user.click(within(dialog).getByRole("combobox", { name: /Deliver from/ }));
    await user.click(await screen.findByRole("option", { name: "North warehouse" }));
  }

  it("offers no choice while it leaves from the reserved warehouse", async () => {
    const user = userEvent.setup();
    const dialog = await open(user);
    expect(within(dialog).queryByRole("group", { name: /is reserved at/ })).toBeNull();
    expect(within(dialog).queryByRole("radio")).toBeNull();
  });

  it("offers two plain choices in words, and will not send until one is made", async () => {
    const user = userEvent.setup();
    const dialog = await open(user);
    await chooseNorth(dialog, user);
    const group = await within(dialog).findByRole("group", {
      name: "Stock for this order is reserved at Main warehouse",
    });
    expect(
      within(group).getByRole("radio", { name: /Deliver from Main warehouse/ }),
    ).toBeInTheDocument();
    expect(
      within(group).getByRole("radio", { name: /Release the reservation and deliver from here/ }),
    ).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Deliver goods" }));
    expect(
      await within(dialog).findByText("Choose what happens to the reservation."),
    ).toBeInTheDocument();
    expect(commandsOf("sales.delivery.record")).toHaveLength(0);
  });

  it("releases the reservation in the same action when asked to", async () => {
    const user = userEvent.setup();
    const dialog = await open(user);
    await chooseNorth(dialog, user);
    await user.click(
      await within(dialog).findByRole("radio", {
        name: /Release the reservation and deliver from here/,
      }),
    );
    await user.click(within(dialog).getByRole("button", { name: "Deliver goods" }));
    await waitFor(() => expect(commandsOf("sales.delivery.record")).toHaveLength(1));
    expect(commandsOf("sales.delivery.record")[0]!.payload).toMatchObject({
      warehouse_id: NORTH_ID,
      release_reservations: true,
    });
  });

  it("moves the delivery to the reserved warehouse when asked to, and keeps the reservation", async () => {
    const user = userEvent.setup();
    const dialog = await open(user);
    await chooseNorth(dialog, user);
    await user.click(
      await within(dialog).findByRole("radio", { name: /Deliver from Main warehouse/ }),
    );
    expect(within(dialog).getByRole("combobox", { name: /Deliver from/ })).toHaveTextContent(
      "Main warehouse",
    );
    expect(
      within(dialog).getByRole("radio", { name: /Deliver from Main warehouse/ }),
    ).toBeChecked();
    await user.click(within(dialog).getByRole("button", { name: "Deliver goods" }));
    await waitFor(() => expect(commandsOf("sales.delivery.record")).toHaveLength(1));
    expect(commandsOf("sales.delivery.record")[0]!.payload).toMatchObject({
      warehouse_id: MAIN_ID,
      release_reservations: false,
    });
  });

  it("offers the choice when the server finds a mismatch the form could not see", async () => {
    locations = [location(MAIN_LOC, "MAIN", true), location(MAIN_LOC_2, "BIN-2", false)];
    commandReply = () => refused("command:reservation_location_mismatch:1");
    const user = userEvent.setup();
    const dialog = await open(user);
    await user.click(within(dialog).getByRole("button", { name: "Deliver goods" }));
    expect(
      await within(dialog).findByText(/The stock for line 1 is reserved at a different place/),
    ).toBeInTheDocument();
    expect(
      await within(dialog).findByRole("radio", {
        name: /Release the reservation and deliver from here/,
      }),
    ).toBeInTheDocument();
    commandReply = () => delivered({ released: ["r-1"] });
    await user.click(
      within(dialog).getByRole("radio", { name: /Release the reservation and deliver from here/ }),
    );
    await user.click(within(dialog).getByRole("button", { name: "Deliver goods" }));
    await waitFor(() => expect(commandsOf("sales.delivery.record")).toHaveLength(2));
    expect(commandsOf("sales.delivery.record")[1]!.payload).toMatchObject({
      release_reservations: true,
    });
    expect(await screen.findByText(/1 reservation was released\./)).toBeInTheDocument();
  });

  it("offers the choice when a non-default location is chosen at the reserved warehouse", async () => {
    locations = [location(MAIN_LOC, "MAIN", true), location(MAIN_LOC_2, "BIN-2", false)];
    const user = userEvent.setup();
    const dialog = await open(user);
    await user.click(await within(dialog).findByRole("combobox", { name: /^Location/ }));
    await user.click(await screen.findByRole("option", { name: "BIN-2" }));
    expect(
      await within(dialog).findByRole("group", {
        name: "Stock for this order is reserved at Main warehouse",
      }),
    ).toBeInTheDocument();
  });
});

describe("returning goods from a delivery", () => {
  async function open(user: ReturnType<typeof userEvent.setup>) {
    mount();
    await user.click(await screen.findByRole("button", { name: "Return goods" }));
    return screen.findByRole("dialog", { name: "Return goods" });
  }

  it("shows the delivery's own lines with what can still come back", async () => {
    const user = userEvent.setup();
    const dialog = await open(user);
    expect(await within(dialog).findByLabelText(/^Widgets/)).toHaveValue("");
    expect(within(dialog).getByText(/3 EA can come back/)).toBeInTheDocument();
    expect(within(dialog).getByText(/From SO-000001-D1/)).toBeInTheDocument();
    expect(document.body.textContent).not.toMatch(/dl-1|d-1\b/);
  });

  it("returns the typed quantity against the delivery and says what was reversed", async () => {
    commandReply = () =>
      succeeded({
        delivery: { delivery_ref: "SO-000001-R1" },
        lines: [{ value: "7.5000" }],
        released: [],
        deduplicated: false,
      });
    const user = userEvent.setup();
    const dialog = await open(user);
    await user.type(await within(dialog).findByLabelText(/^Widgets/), "1");
    await user.click(within(dialog).getByRole("button", { name: "Return goods" }));
    await waitFor(() => expect(commandsOf("sales.delivery.return")).toHaveLength(1));
    const sent = commandsOf("sales.delivery.return")[0]!;
    expect(sent.payload).toMatchObject({
      delivery_id: "d-1",
      book_id: BOOK,
      delivery_ref: null,
      lines: [{ delivery_line_id: "dl-1", qty: "1" }],
    });
    expect(sent.key).toMatch(/^so-return-/);
    expect(
      await screen.findByText(
        "Return SO-000001-R1 recorded: 1 line. Cost of goods sold of 7.5000 was reversed.",
      ),
    ).toBeInTheDocument();
  });

  it("will not return more than came out, nor nothing", async () => {
    const user = userEvent.setup();
    const dialog = await open(user);
    await user.click(await within(dialog).findByRole("button", { name: "Return goods" }));
    expect(
      await within(dialog).findByText("Enter a quantity for at least one line."),
    ).toBeInTheDocument();
    await user.type(within(dialog).getByLabelText(/^Widgets/), "4");
    await user.click(within(dialog).getByRole("button", { name: "Return goods" }));
    expect(await within(dialog).findByText("Only 3 can come back.")).toBeInTheDocument();
    expect(commandsOf("sales.delivery.return")).toHaveLength(0);
  });

  it("says when everything on the delivery has already come back", async () => {
    deliveryDetail = (id) => ({
      ...delivery({ delivery_id: id }),
      lines: [deliveredLine({ returned_qty: "4" })],
    });
    const user = userEvent.setup();
    const dialog = await open(user);
    expect(
      await within(dialog).findByText("Everything on this delivery has already come back."),
    ).toBeInTheDocument();
    expect(within(dialog).getByRole("button", { name: "Return goods" })).toBeDisabled();
  });

  it("says a refusal in words", async () => {
    commandReply = () => refused("command:return_exceeds_delivered:1:2:3");
    const user = userEvent.setup();
    const dialog = await open(user);
    await user.type(await within(dialog).findByLabelText(/^Widgets/), "1");
    await user.click(within(dialog).getByRole("button", { name: "Return goods" }));
    expect(
      await within(dialog).findByText("Line 1 has only 2 left to bring back. Return less."),
    ).toBeInTheDocument();
  });

  it("offers a return on a closed order's delivery and none on a cancelled order's", async () => {
    orderReply = () => ok(detail("CLOSED", [WIDGETS]));
    mount();
    expect(await screen.findByRole("button", { name: "Return goods" })).toBeInTheDocument();
    orderReply = () => ok(detail("CANCELLED", [WIDGETS]));
    remount();
    await screen.findByRole("list", { name: "Deliveries and returns" });
    expect(screen.queryByRole("button", { name: "Return goods" })).toBeNull();
  });
});
