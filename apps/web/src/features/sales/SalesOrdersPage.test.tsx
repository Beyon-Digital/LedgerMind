import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace, resolveActiveWorkspace } from "../../lib/active-workspace";
import type { SalesOrderRow } from "./salesApi";
import { SalesOrdersPage } from "./SalesOrdersPage";

const TENANT = "sales-tenant";
const BOOK = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee";
const NORTHWIND = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const CONTOSO = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
const SO_A = "11111111-1111-4111-8111-111111111111";
const SO_B = "22222222-2222-4222-8222-222222222222";
const SO_NEW = "33333333-3333-4333-8333-333333333333";
const MAIN = "44444444-4444-4444-8444-444444444444";

const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });
const ok = (data: unknown) => json({ ok: true, data });
const page = (items: unknown[], next: string | null = null) => ok({ items, next_cursor: next });

const order = (over: Partial<SalesOrderRow>): SalesOrderRow => ({
  sales_order_id: SO_A,
  order_number: "SO-000001",
  order_ref: "PO-7731",
  party_id: NORTHWIND,
  customer_name: "Northwind Retail",
  currency: "EUR",
  order_date: "2026-06-10",
  requested_date: null,
  lifecycle: "PARTIALLY_DELIVERED",
  reserve_stock: false,
  warehouse_id: null,
  warehouse_name: null,
  book_id: BOOK,
  ordered_total: "239.4568",
  memo: null,
  line_count: 5,
  lines_delivered: 2,
  confirmed_at: "2026-06-10T10:00:00+00:00",
  closed_at: null,
  row_version: 4,
  created_at: "2026-06-10T10:00:00+00:00",
  ...over,
});

const ORDER_A = order({});
const ORDER_B = order({
  sales_order_id: SO_B,
  order_number: null,
  order_ref: null,
  party_id: CONTOSO,
  customer_name: "Contoso",
  lifecycle: "DRAFT",
  ordered_total: "1.0000",
  line_count: 1,
  lines_delivered: 0,
  created_at: "2026-06-12T10:00:00+00:00",
});

const customer = (id: string, name: string) => ({
  party_id: id,
  display_name: name,
  party_kind: "ORGANIZATION",
  status: "ACTIVE",
  external_ref: null,
  roles: ["CUSTOMER"],
  email: null,
  phone: null,
  tax_id: null,
  row_version: 1,
  sort_key: name.toLowerCase(),
});

const catalogItem = (id: string, label: string, over: Record<string, unknown> = {}) => ({
  catalog_item_id: id,
  sku: label.toUpperCase().slice(0, 3),
  label,
  description: "",
  item_kind: "GOOD",
  uom_code: "EA",
  status: "ACTIVE",
  row_version: 1,
  hsn_sac: null,
  tax_category: null,
  inv_item_id: null,
  stock_name: null,
  prices: [],
  ...over,
});

interface Call {
  path: string;
  url: URL;
  key: string | null;
  payload: Record<string, unknown> | null;
}
let calls: Call[];
let orders: (url: URL) => Response;
let commandReply: () => Response;
let client: QueryClient;

const commandCalls = (op: string) => calls.filter((c) => c.path.endsWith(`/commands/${op}`));
const listCalls = () => calls.filter((c) => c.path.endsWith("/sales/list_orders"));

const refused = (reason: string) =>
  json({
    receipt: { state: "DENIED", error_code: "FORBIDDEN", error_reason: reason },
    effects: [],
  });
const created = () =>
  json({
    receipt: {
      state: "SUCCEEDED",
      result: { order: { sales_order_id: SO_NEW, lifecycle: "DRAFT" }, lines: [] },
    },
    effects: [],
  });

beforeEach(() => {
  calls = [];
  orders = () => page([ORDER_B, ORDER_A]);
  commandReply = created;
  clearWorkspace();
  resolveActiveWorkspace({
    tenant_mappings: [{ tenant_id: TENANT }],
    active_tenant_context: TENANT,
  });
  window.history.replaceState({}, "", "/app/tools/sales");
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "token",
    getTenantId: () => TENANT,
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
      if (path.endsWith("/sales/list_orders")) return orders(url);
      if (path.includes("/commands/")) return commandReply();
      if (path.includes("/outcomes/")) return json({}, 503);
      if (path.endsWith("/context/active_primary_book")) return ok(BOOK);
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
      if (path.endsWith("/commercial/search_parties")) {
        const q = (url.searchParams.get("q") ?? "").toLowerCase();
        return page(
          [customer(NORTHWIND, "Northwind Retail"), customer(CONTOSO, "Contoso")].filter((c) =>
            c.display_name.toLowerCase().includes(q),
          ),
        );
      }
      if (path.endsWith("/commercial/list_catalog_items")) {
        return page([
          catalogItem("c-stock", "Widget", {
            inv_item_id: "inv-1",
            stock_name: "Widget",
            prices: [{ currency: "EUR", unit_price: "19.99" }],
          }),
          catalogItem("c-plain", "Consulting", { item_kind: "SERVICE", uom_code: "HR" }),
        ]);
      }
      if (path.endsWith("/inventory/list_warehouses")) {
        return page([
          {
            warehouse_id: MAIN,
            code: "MAIN",
            name: "Main warehouse",
            lifecycle: "ACTIVE",
            row_version: 0,
            location_count: 1,
            on_hand_value: "0.0000",
          },
        ]);
      }
      throw new Error(`Unexpected transport call: ${path}`);
    }) as typeof fetch,
  });
  client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
});

afterEach(() => {
  cleanup();
  client.clear();
  clearWorkspace();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

function mount() {
  return render(
    <QueryClientProvider client={client}>
      <SalesOrdersPage />
    </QueryClientProvider>,
  );
}

describe("the sales orders list", () => {
  it("shows each order's customer, number, status and delivery progress in words", async () => {
    mount();
    expect(screen.getByRole("status", { name: "Loading orders" })).toBeInTheDocument();
    const list = await screen.findByRole("list", { name: "Sales orders" });
    const [draft, partial] = within(list).getAllByRole("listitem");
    expect(within(draft!).getByText("Contoso")).toBeInTheDocument();
    expect(within(draft!).getByText(/Not numbered yet/)).toBeInTheDocument();
    expect(within(draft!).getByText("Draft")).toBeInTheDocument();
    expect(within(draft!).getByText("Not confirmed")).toBeInTheDocument();
    expect(within(partial!).getByText("Northwind Retail")).toBeInTheDocument();
    expect(
      within(partial!).getByText(/SO-000001 · PO-7731 · Jun 10, 2026 · 5 lines/),
    ).toBeInTheDocument();
    expect(within(partial!).getByText("Part delivered")).toBeInTheDocument();
    expect(within(partial!).getByText("2 of 5 lines delivered")).toBeInTheDocument();
    expect(within(partial!).getByText("239.4568")).toBeInTheDocument();
    expect(within(partial!).getByRole("link")).toHaveAttribute("href", `/app/tools/sales/${SO_A}`);
    expect(document.body.textContent).not.toMatch(/11111111|aaaaaaaa|eeeeeeee/);
  });

  it("stacks each row into one block until the page's own width fits the columns", async () => {
    mount();
    const list = await screen.findByRole("list", { name: "Sales orders" });
    expect(list.closest(".\\@container")).not.toBeNull();
    for (const link of within(list).getAllByRole("link")) {
      expect(link.className).toContain("grid-cols-1");
      expect(link.className).toContain("@3xl:grid-cols-12");
    }
  });

  it("puts one primary action in the header", async () => {
    mount();
    await screen.findByRole("list", { name: "Sales orders" });
    const buttons = screen.getAllByRole("button", { name: "New sales order" });
    expect(buttons).toHaveLength(1);
  });

  it("filters by status and by customer, and clears the filters", async () => {
    const user = userEvent.setup();
    mount();
    await screen.findByRole("list", { name: "Sales orders" });
    await user.click(screen.getByRole("button", { name: /^Filters/ }));
    await user.click(screen.getByRole("combobox", { name: "Status" }));
    await user.click(await screen.findByRole("option", { name: "Part delivered" }));
    await waitFor(() =>
      expect(
        listCalls().some((c) => c.url.searchParams.get("lifecycle") === "PARTIALLY_DELIVERED"),
      ).toBe(true),
    );
    await user.click(screen.getByRole("combobox", { name: "Customer" }));
    await user.click(await screen.findByRole("option", { name: /Northwind Retail/ }));
    await waitFor(() =>
      expect(listCalls().some((c) => c.url.searchParams.get("party_id") === NORTHWIND)).toBe(true),
    );
  });

  it("says no order matches the filters, with one way back", async () => {
    const user = userEvent.setup();
    orders = (url) => (url.searchParams.get("lifecycle") ? page([]) : page([ORDER_A]));
    mount();
    await screen.findByRole("list", { name: "Sales orders" });
    await user.click(screen.getByRole("button", { name: /^Filters/ }));
    await user.click(screen.getByRole("combobox", { name: "Status" }));
    await user.click(await screen.findByRole("option", { name: "Cancelled" }));
    expect(await screen.findByText("No orders match these filters.")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Clear filters" }));
    expect(await screen.findByRole("list", { name: "Sales orders" })).toBeInTheDocument();
  });

  it("says there are no orders in one sentence, and the empty state carries the one action", async () => {
    orders = () => page([]);
    mount();
    expect(await screen.findByText("No sales orders yet.")).toBeInTheDocument();
    expect(screen.getAllByRole("button", { name: "New sales order" })).toHaveLength(1);
  });

  it("shows a failed read with a way to try again", async () => {
    const user = userEvent.setup();
    let fail = true;
    orders = () => (fail ? json({ error: { message: "down" } }, 500) : page([ORDER_A]));
    mount();
    const retry = await screen.findByRole("button", { name: "Try again" });
    fail = false;
    await user.click(retry);
    expect(await screen.findByRole("list", { name: "Sales orders" })).toBeInTheDocument();
  });

  it("loads the next page on request", async () => {
    const user = userEvent.setup();
    orders = (url) =>
      url.searchParams.get("cursor") ? page([ORDER_A]) : page([ORDER_B], "next-page");
    mount();
    await screen.findByText("Contoso");
    expect(screen.queryByText("Northwind Retail")).toBeNull();
    await user.click(screen.getByRole("button", { name: "Show more orders" }));
    expect(await screen.findByText("Northwind Retail")).toBeInTheDocument();
  });
});

describe("creating a sales order", () => {
  async function open(user: ReturnType<typeof userEvent.setup>) {
    mount();
    await screen.findByRole("list", { name: "Sales orders" });
    await user.click(screen.getByRole("button", { name: "New sales order" }));
    const dialog = await screen.findByRole("dialog");
    await waitFor(() =>
      expect(within(dialog).getByRole("button", { name: "Create order" })).toBeEnabled(),
    );
    return dialog;
  }

  async function pickCustomer(dialog: HTMLElement, user: ReturnType<typeof userEvent.setup>) {
    await user.click(within(dialog).getByRole("combobox", { name: /^Customer/ }));
    await user.click(await screen.findByRole("option", { name: /Northwind Retail/ }));
  }

  it("checks the form before sending", async () => {
    const user = userEvent.setup();
    const dialog = await open(user);
    await user.click(within(dialog).getByRole("button", { name: "Create order" }));
    expect(await within(dialog).findByText("Choose a customer.")).toBeInTheDocument();
    expect(within(dialog).getByText("Describe what you are selling.")).toBeInTheDocument();
    expect(within(dialog).getByText("Enter a unit price.")).toBeInTheDocument();
    expect(commandCalls("sales.order.create")).toHaveLength(0);
  });

  it("shows the exact total, discount included, as the lines are typed", async () => {
    const user = userEvent.setup();
    const dialog = await open(user);
    const line = within(within(dialog).getByRole("group", { name: "Line 1" }));
    await user.clear(line.getByLabelText(/^Quantity/));
    await user.type(line.getByLabelText(/^Quantity/), "3");
    await user.type(line.getByLabelText(/^Unit price/), "19.99");
    await user.type(line.getByLabelText(/^Discount/), "10");
    // The line's own total and the order total.
    expect(within(dialog).getAllByText("53.9730")).toHaveLength(2);
    await user.click(within(dialog).getByRole("button", { name: "Add line" }));
    const second = within(within(dialog).getByRole("group", { name: "Line 2" }));
    await user.type(second.getByLabelText(/^Unit price/), "0.5");
    expect(within(dialog).getByText("54.4730")).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Remove line 1" }));
    expect(within(dialog).getAllByText("0.5000")).toHaveLength(2);
  });

  it("creates the order with the typed values and opens its page", async () => {
    const user = userEvent.setup();
    const dialog = await open(user);
    await pickCustomer(dialog, user);
    await user.type(within(dialog).getByLabelText(/^Customer's reference/), "PO-7731");
    const line = within(within(dialog).getByRole("group", { name: "Line 1" }));
    await user.click(line.getByRole("combobox", { name: /^Item/ }));
    await user.click(await screen.findByRole("option", { name: /Widget/ }));
    // The item fills its words and its price in the books' currency.
    expect(line.getByLabelText(/^Description/)).toHaveValue("Widget");
    expect(line.getByLabelText(/^Unit$/)).toHaveValue("EA");
    expect(line.getByLabelText(/^Unit price/)).toHaveValue("19.99");
    expect(line.getByText(/Tracked in stock/)).toBeInTheDocument();
    await user.clear(line.getByLabelText(/^Quantity/));
    await user.type(line.getByLabelText(/^Quantity/), "12.5");
    await user.click(within(dialog).getByRole("button", { name: "Create order" }));

    await waitFor(() => expect(window.location.pathname).toBe(`/app/tools/sales/${SO_NEW}`));
    const sent = commandCalls("sales.order.create");
    expect(sent).toHaveLength(1);
    expect(sent[0]!.payload).toMatchObject({
      book_id: BOOK,
      party_id: NORTHWIND,
      order_ref: "PO-7731",
      requested_date: null,
      warehouse_id: null,
      reserve_stock: false,
      memo: null,
      lines: [
        {
          catalog_item_id: "c-stock",
          description: "Widget",
          uom_code: "EA",
          ordered_qty: "12.5",
          unit_price: "19.99",
          discount_percent: "0",
          tax_code: null,
        },
      ],
    });
    expect(String(sent[0]!.payload!.order_date)).toMatch(/^\d{4}-\d{2}-\d{2}$/);
    expect(sent[0]!.key).toMatch(/^so-create-/);
  });

  it("needs a warehouse to reserve stock, and sends it", async () => {
    const user = userEvent.setup();
    const dialog = await open(user);
    await pickCustomer(dialog, user);
    const line = within(within(dialog).getByRole("group", { name: "Line 1" }));
    await user.type(line.getByLabelText(/^Description/), "Widgets");
    await user.type(line.getByLabelText(/^Unit price/), "2");
    await user.click(
      within(dialog).getByRole("checkbox", { name: /Reserve stock when the order is confirmed/ }),
    );
    await user.click(within(dialog).getByRole("button", { name: "Create order" }));
    expect(
      await within(dialog).findByText("Choose the warehouse the stock is reserved at."),
    ).toBeInTheDocument();
    expect(commandCalls("sales.order.create")).toHaveLength(0);

    await user.click(within(dialog).getByRole("combobox", { name: /^Warehouse/ }));
    await user.click(await screen.findByRole("option", { name: "Main warehouse" }));
    await user.click(within(dialog).getByRole("button", { name: "Create order" }));
    await waitFor(() => expect(commandCalls("sales.order.create")).toHaveLength(1));
    expect(commandCalls("sales.order.create")[0]!.payload).toMatchObject({
      warehouse_id: MAIN,
      reserve_stock: true,
    });
  });

  it("says a refusal in words, with a fresh key for the next try", async () => {
    commandReply = () => refused("command:party_not_customer");
    const user = userEvent.setup();
    const dialog = await open(user);
    await pickCustomer(dialog, user);
    const line = within(within(dialog).getByRole("group", { name: "Line 1" }));
    await user.type(line.getByLabelText(/^Description/), "Widgets");
    await user.type(line.getByLabelText(/^Unit price/), "2");
    await user.click(within(dialog).getByRole("button", { name: "Create order" }));
    expect(
      await within(dialog).findByText(
        "That party is not set up as a customer. Choose another customer.",
      ),
    ).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Create order" }));
    await waitFor(() => expect(commandCalls("sales.order.create")).toHaveLength(2));
    const [first, second] = commandCalls("sales.order.create");
    expect(second!.key).not.toBe(first!.key);
    expect(document.body.textContent).not.toMatch(/party_not_customer/);
  });

  it("keeps the same key when the outcome is unknown, so a retry records it once", async () => {
    let lost = true;
    commandReply = () => (lost ? json({ error: { message: "down" } }, 503) : created());
    const user = userEvent.setup();
    const dialog = await open(user);
    await pickCustomer(dialog, user);
    const line = within(within(dialog).getByRole("group", { name: "Line 1" }));
    await user.type(line.getByLabelText(/^Description/), "Widgets");
    await user.type(line.getByLabelText(/^Unit price/), "2");
    await user.click(within(dialog).getByRole("button", { name: "Create order" }));
    expect(
      await within(dialog).findByText(/we could not confirm whether this was recorded/),
    ).toBeInTheDocument();
    const tryAgain = within(dialog).getByRole("button", { name: "Try again" });
    lost = false;
    await user.click(tryAgain);
    await waitFor(() => expect(window.location.pathname).toBe(`/app/tools/sales/${SO_NEW}`));
    const keys = new Set(commandCalls("sales.order.create").map((c) => c.key));
    expect(keys.size).toBe(1);
  });
});
