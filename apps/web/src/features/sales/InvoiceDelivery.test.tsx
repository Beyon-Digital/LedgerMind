import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import type { LocationRow, StockDefaults, WarehouseRow } from "../inventory/stockApi";
import { InvoiceDeliveryPanel } from "./InvoiceDelivery";
import type {
  DeliveryDetail,
  DeliveryRow,
  FulfilmentState,
  InvoiceFulfilment,
  InvoiceStockLine,
} from "./salesApi";

const INVOICE = "11111111-1111-4111-8111-111111111111";
const BOOK = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee";
const MAIN_ID = "21111111-1111-4111-8111-111111111111";
const MAIN_LOC = "33333333-3333-4333-8333-333333333333";

const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });
const ok = (data: unknown) => json({ ok: true, data });
const page = (items: unknown[]) => ok({ items, next_cursor: null });

const stock = (over: Partial<InvoiceStockLine>): InvoiceStockLine => ({
  line_id: "il-1",
  ordinal: 1,
  description: "Widgets",
  uom_code: "EA",
  item_sku: "WID-1",
  item_name: "Widget",
  quantity: "5",
  delivered_qty: "3",
  returned_qty: "2",
  to_deliver: "2",
  ...over,
});
const WIDGETS = stock({});
const BOXES = stock({
  line_id: "il-2",
  ordinal: 2,
  description: "Gadgets",
  uom_code: "BOX",
  item_name: "Gadget",
  quantity: "2",
  delivered_qty: "1",
  returned_qty: "0",
  to_deliver: "1",
});

const fulfilment = (
  state: FulfilmentState,
  lines: InvoiceStockLine[],
  over: Partial<InvoiceFulfilment> = {},
): InvoiceFulfilment => ({
  header_id: INVOICE,
  state,
  fulfillment_version: 3,
  quantity_ordered: "7",
  quantity_fulfilled: "4",
  invoice_status: "ISSUED",
  book_id: BOOK,
  invoice_number: "INV-000042",
  lines,
  ...over,
});

const delivery = (over: Partial<DeliveryRow>): DeliveryRow => ({
  delivery_id: "d-1",
  doc_kind: "DELIVERY",
  source_kind: "INVOICE",
  sales_order_id: null,
  order_number: null,
  header_id: INVOICE,
  invoice_number: "INV-000042",
  customer_name: "Northwind Retail",
  returns_delivery_id: null,
  delivery_ref: "INV-000042-D1",
  delivery_date: "2026-06-12",
  warehouse_id: MAIN_ID,
  warehouse_name: "Main warehouse",
  book_id: BOOK,
  line_count: 2,
  total_value: "40.0000",
  created_at: "2026-06-12T09:00:00+00:00",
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
const location = (id: string): LocationRow => ({
  location_id: id,
  warehouse_id: MAIN_ID,
  warehouse_code: "MAIN",
  warehouse_name: "Main warehouse",
  code: "MAIN",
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

interface Call {
  path: string;
  url: URL;
  key: string | null;
  payload: Record<string, unknown> | null;
}
let calls: Call[];
let fulfilmentReply: () => Response;
let deliveries: DeliveryRow[];
let commandReply: () => Response;
let client: QueryClient;

const commandsOf = (op: string) => calls.filter((c) => c.path.endsWith(`/commands/${op}`));
const succeeded = (result: Record<string, unknown> = {}) =>
  json({ receipt: { state: "SUCCEEDED", result }, effects: [] });
const refused = (reason: string) =>
  json({
    receipt: { state: "DENIED", error_code: "FORBIDDEN", error_reason: reason },
    effects: [],
  });
const delivered = () =>
  succeeded({
    delivery: { delivery_ref: "INV-000042-D2" },
    lines: [{ value: "20.0000" }],
    released: [],
    deduplicated: false,
  });

beforeEach(() => {
  calls = [];
  fulfilmentReply = () => ok(fulfilment("PARTIAL", [WIDGETS, BOXES]));
  deliveries = [delivery({})];
  commandReply = delivered;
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
      if (path.includes("/commands/")) return commandReply();
      if (path.includes("/outcomes/")) return json({}, 503);
      if (path.endsWith("/sales/invoice_fulfilment")) return fulfilmentReply();
      if (path.endsWith("/sales/list_deliveries")) return page(deliveries);
      if (path.endsWith("/sales/get_delivery")) {
        const found: DeliveryDetail = {
          ...delivery({ delivery_id: url.searchParams.get("delivery_id") ?? "" }),
          lines: [
            {
              delivery_line_id: "dl-1",
              seq: 1,
              sales_line_id: null,
              order_line_seq: 1,
              description: "Widgets",
              uom_code: "EA",
              item_sku: "WID-1",
              item_name: "Widget",
              inv_item_id: "i-1",
              location_code: "MAIN",
              location_id: MAIN_LOC,
              qty: "3",
              base_qty: "3",
              value: "30.0000",
              returns_delivery_line_id: null,
              returned_qty: "2",
              returned_value: "20.0000",
            },
          ],
        };
        return ok(found);
      }
      if (path.endsWith("/context/active_primary_book")) return ok(BOOK);
      if (path.endsWith("/inventory/list_warehouses")) {
        return page([warehouse(MAIN_ID, "MAIN", "Main warehouse")]);
      }
      if (path.endsWith("/inventory/list_locations")) return page([location(MAIN_LOC)]);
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
      <InvoiceDeliveryPanel headerId={INVOICE} />
    </QueryClientProvider>,
  );
}

describe("delivery on an issued invoice", () => {
  it("shows where delivery stands in words, with returned quantity apart from delivered", async () => {
    mount();
    // Nothing is shown until the read says the invoice has goods in stock.
    expect(screen.queryByRole("heading", { name: "Delivery" })).toBeNull();
    expect(await screen.findByText("Part delivered")).toBeInTheDocument();
    const lines = await screen.findByRole("list", { name: "Goods to deliver" });
    const [widgets, gadgets] = within(lines).getAllByRole("listitem");
    const first = within(widgets!);
    expect(first.getByText("Widgets")).toBeInTheDocument();
    expect(first.getByText("Widget · EA")).toBeInTheDocument();
    for (const [label, value] of [
      ["Invoiced", "5"],
      ["Delivered", "3"],
      ["Returned", "2"],
      ["To deliver", "2"],
    ] as const) {
      expect(first.getByText(label).nextElementSibling).toHaveTextContent(value);
    }
    expect(within(gadgets!).getByText("Returned").nextElementSibling).toHaveTextContent("0");
    expect(document.body.textContent).not.toMatch(/il-1|11111111|eeeeeeee/);
  });

  it("stacks each line until the card's own width fits the columns", async () => {
    mount();
    const lines = await screen.findByRole("list", { name: "Goods to deliver" });
    expect(lines.closest(".\\@container")).not.toBeNull();
    for (const item of within(lines).getAllByRole("listitem")) {
      expect(item.className).toContain("grid-cols-1");
      expect(item.className).toContain("@3xl:grid-cols-12");
    }
    const label = within(lines).getAllByText("Invoiced")[0]!;
    expect(label.className).toContain("@3xl:sr-only");
    expect(label.nextElementSibling!.className).toContain("tabular-nums");
  });

  it.each([
    ["NOT_STARTED", "Nothing delivered yet", true],
    ["PARTIAL", "Part delivered", true],
    ["FULFILLED", "Fully delivered", false],
    ["CANCELLED", "Cancelled", false],
  ] as const)(
    "says %s in words and offers Deliver only while goods are left",
    async (state, words, offered) => {
      fulfilmentReply = () => ok(fulfilment(state, [WIDGETS]));
      mount();
      expect(await screen.findByText(words)).toBeInTheDocument();
      expect(!!screen.queryByRole("button", { name: "Deliver goods" })).toBe(offered);
    },
  );

  it("offers no delivery when no line has anything left to deliver", async () => {
    fulfilmentReply = () =>
      ok(fulfilment("PARTIAL", [stock({ delivered_qty: "5", to_deliver: "0" })]));
    mount();
    await screen.findByText("Part delivered");
    expect(screen.queryByRole("button", { name: "Deliver goods" })).toBeNull();
  });

  it("shows nothing for an invoice with no goods tracked in stock", async () => {
    fulfilmentReply = () => ok(fulfilment("NOT_STARTED", []));
    const { container } = mount();
    await waitFor(() =>
      expect(calls.some((c) => c.path.endsWith("/sales/invoice_fulfilment"))).toBe(true),
    );
    await waitFor(() => expect(screen.queryByRole("status")).toBeNull());
    expect(container.textContent).toBe("");
  });

  it("shows nothing for an invoice that has no delivery record", async () => {
    fulfilmentReply = () => json({ error: { code: "RESOURCE_NOT_FOUND" } }, 404);
    const { container } = mount();
    await waitFor(() => expect(screen.queryByRole("status")).toBeNull());
    expect(container.textContent).toBe("");
  });

  it("shows a failed read with a way to try again", async () => {
    let fail = true;
    fulfilmentReply = () =>
      fail
        ? json({ error: { message: "Delivery is unavailable." } }, 500)
        : ok(fulfilment("PARTIAL", [WIDGETS]));
    const user = userEvent.setup();
    mount();
    const alert = await screen.findByRole("alert");
    fail = false;
    await user.click(within(alert).getByRole("button", { name: "Try again" }));
    expect(await screen.findByText("Part delivered")).toBeInTheDocument();
  });

  it("lists the invoice's deliveries and asks for them by the invoice's header", async () => {
    deliveries = [
      delivery({
        delivery_id: "d-2",
        doc_kind: "RETURN",
        delivery_ref: "INV-000042-R1",
        returns_delivery_id: "d-1",
        total_value: "20.0000",
      }),
      delivery({}),
    ];
    mount();
    const list = await screen.findByRole("list", { name: "Deliveries and returns" });
    const [back, first] = within(list).getAllByRole("listitem");
    expect(within(back!).getByText("Return INV-000042-R1")).toBeInTheDocument();
    expect(within(back!).getByText(/Corrects INV-000042-D1/)).toBeInTheDocument();
    expect(within(first!).getByRole("button", { name: "Return goods" })).toBeInTheDocument();
    const asked = calls.find((c) => c.path.endsWith("/sales/list_deliveries"));
    expect(asked?.url.searchParams.get("header_id")).toBe(INVOICE);
    expect(asked?.url.searchParams.get("sales_order_id")).toBeNull();
  });

  it("says nothing has been delivered yet in one sentence", async () => {
    deliveries = [];
    mount();
    expect(await screen.findByText("Nothing has been delivered yet.")).toBeInTheDocument();
  });
});

describe("delivering an invoice", () => {
  async function open(user: ReturnType<typeof userEvent.setup>) {
    mount();
    await user.click(await screen.findByRole("button", { name: "Deliver goods" }));
    const dialog = await screen.findByRole("dialog", { name: "Deliver goods" });
    await within(dialog).findByLabelText(/^Widgets/);
    return dialog;
  }

  it("starts every line at what is still to deliver and says the delivery will be complete", async () => {
    const user = userEvent.setup();
    const dialog = await open(user);
    expect(within(dialog).getByLabelText(/^Widgets/)).toHaveValue("2");
    expect(within(dialog).getByLabelText(/^Gadgets/)).toHaveValue("1");
    expect(within(dialog).getByText(/Against invoice INV-000042/)).toBeInTheDocument();
    expect(
      within(dialog).getByText(/This completes the delivery of the invoice/),
    ).toBeInTheDocument();
    expect(within(dialog).getByRole("combobox", { name: /Deliver from/ })).toHaveTextContent(
      "Main warehouse",
    );
  });

  it("delivers the rest and sends the state the server will derive: fulfilled", async () => {
    const user = userEvent.setup();
    const dialog = await open(user);
    await user.click(within(dialog).getByRole("button", { name: "Deliver goods" }));
    await waitFor(() => expect(commandsOf("commercial.document.fulfill")).toHaveLength(1));
    const sent = commandsOf("commercial.document.fulfill")[0]!;
    expect(sent.payload).toMatchObject({
      header_id: INVOICE,
      expected_fulfillment_version: 3,
      state: "FULFILLED",
      quantity_fulfilled: "0",
      warehouse_id: MAIN_ID,
      location_id: null,
      book_id: BOOK,
      lines: [
        { line_id: "il-1", qty: "2" },
        { line_id: "il-2", qty: "1" },
      ],
    });
    expect(String(sent.payload!.delivery_date)).toMatch(/^\d{4}-\d{2}-\d{2}$/);
    expect(sent.key).toMatch(/^inv-deliver-/);
    expect(
      await screen.findByText(
        "Delivery INV-000042-D2 recorded: 1 line. Cost of goods sold of 20.0000 was posted.",
      ),
    ).toBeInTheDocument();
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("sends part delivered when a line is left short, and drops a line with no quantity", async () => {
    const user = userEvent.setup();
    const dialog = await open(user);
    await user.clear(within(dialog).getByLabelText(/^Widgets/));
    await user.type(within(dialog).getByLabelText(/^Widgets/), "0.5");
    await user.clear(within(dialog).getByLabelText(/^Gadgets/));
    expect(
      within(dialog).getByText(/Some of the invoice is still to deliver afterwards/),
    ).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Deliver goods" }));
    await waitFor(() => expect(commandsOf("commercial.document.fulfill")).toHaveLength(1));
    expect(commandsOf("commercial.document.fulfill")[0]!.payload).toMatchObject({
      state: "PARTIAL",
      lines: [{ line_id: "il-1", qty: "0.5" }],
    });
  });

  it("will not send a quantity above what is left, nor an empty delivery", async () => {
    const user = userEvent.setup();
    const dialog = await open(user);
    await user.clear(within(dialog).getByLabelText(/^Widgets/));
    await user.type(within(dialog).getByLabelText(/^Widgets/), "3");
    await user.click(within(dialog).getByRole("button", { name: "Deliver goods" }));
    expect(await within(dialog).findByText("Only 2 is left to deliver.")).toBeInTheDocument();
    await user.clear(within(dialog).getByLabelText(/^Widgets/));
    await user.clear(within(dialog).getByLabelText(/^Gadgets/));
    await user.click(within(dialog).getByRole("button", { name: "Deliver goods" }));
    expect(
      await within(dialog).findByText("Enter a quantity for at least one line."),
    ).toBeInTheDocument();
    expect(commandsOf("commercial.document.fulfill")).toHaveLength(0);
  });

  it("says a refusal in words and keeps the dialog open", async () => {
    commandReply = () => refused("command:capability:inventory:issue");
    const user = userEvent.setup();
    const dialog = await open(user);
    await user.click(within(dialog).getByRole("button", { name: "Deliver goods" }));
    expect(
      await within(dialog).findByText(/You do not have permission to take stock out/),
    ).toBeInTheDocument();
    expect(document.body.textContent).not.toMatch(/capability:inventory:issue/);
  });

  it("says when the delivery moved under the person, and keeps the same key when the outcome is unknown", async () => {
    commandReply = () => refused("command:fulfillment:11111111-1111-4111-8111-111111111111");
    const user = userEvent.setup();
    const dialog = await open(user);
    await user.click(within(dialog).getByRole("button", { name: "Deliver goods" }));
    expect(
      await within(dialog).findByText(/This invoice's delivery changed while you were working/),
    ).toBeInTheDocument();

    let lost = true;
    commandReply = () => (lost ? json({ error: { message: "down" } }, 503) : delivered());
    await user.click(within(dialog).getByRole("button", { name: "Deliver goods" }));
    expect(
      await within(dialog).findByText(/we could not confirm whether this was recorded/),
    ).toBeInTheDocument();
    lost = false;
    await user.click(within(dialog).getByRole("button", { name: "Deliver goods" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    const unknownKeys = commandsOf("commercial.document.fulfill")
      .slice(1)
      .map((c) => c.key);
    expect(new Set(unknownKeys).size).toBe(1);
  });
});

describe("returning goods from an invoice's delivery", () => {
  it("returns from a fully delivered invoice and says what was reversed", async () => {
    fulfilmentReply = () => ok(fulfilment("FULFILLED", [WIDGETS]));
    commandReply = () =>
      succeeded({
        delivery: { delivery_ref: "INV-000042-R1" },
        lines: [{ value: "10.0000" }],
        released: [],
        deduplicated: false,
      });
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("button", { name: "Return goods" }));
    const dialog = await screen.findByRole("dialog", { name: "Return goods" });
    // The delivery's lines are named from the invoice's own lines.
    expect(await within(dialog).findByLabelText(/^Widgets/)).toBeInTheDocument();
    expect(within(dialog).getByText(/1 EA can come back/)).toBeInTheDocument();
    await user.type(within(dialog).getByLabelText(/^Widgets/), "1");
    await user.click(within(dialog).getByRole("button", { name: "Return goods" }));
    await waitFor(() => expect(commandsOf("sales.delivery.return")).toHaveLength(1));
    expect(commandsOf("sales.delivery.return")[0]!.payload).toMatchObject({
      delivery_id: "d-1",
      book_id: BOOK,
      lines: [{ delivery_line_id: "dl-1", qty: "1" }],
    });
    expect(
      await screen.findByText(
        "Return INV-000042-R1 recorded: 1 line. Cost of goods sold of 10.0000 was reversed.",
      ),
    ).toBeInTheDocument();
  });
});
