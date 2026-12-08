import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace, resolveActiveWorkspace } from "../../lib/active-workspace";
import type {
  CycleReport,
  ReorderLine,
  ReorderSuggestions,
  StockAging,
  TurnaroundFigures,
} from "./turnaroundApi";
import { TurnaroundPage } from "./TurnaroundPage";

const TENANT = "turnaround-tenant";
const BOOK = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee";
const ITEM = "11111111-1111-4111-8111-111111111111";
const ITEM_2 = "12121212-1212-4212-8212-121212121212";
const MAIN = "22222222-2222-4222-8222-222222222222";
const VENDOR = "33333333-3333-4333-8333-333333333333";
const CATALOG = "44444444-4444-4444-8444-444444444444";
const PO_NEW = "55555555-5555-4555-8555-555555555555";

const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });
const ok = (data: unknown) => json({ ok: true, data });
const page = (items: unknown[]) => ok({ items, next_cursor: null });

const DUE: ReorderLine = {
  item_id: ITEM,
  sku: "WID-1",
  item_name: "Widget",
  warehouse_id: MAIN,
  warehouse_code: "MAIN",
  warehouse_name: "Main warehouse",
  uom: "EA",
  reorder_point: "10",
  reorder_qty: "24",
  lead_time_days: 7,
  rule_version: 2,
  preferred_vendor_party_id: VENDOR,
  vendor_name: "Acme Supplies",
  on_hand: "12",
  reserved: "2",
  on_order: "0",
  open_demand: "4",
  projected: "6",
  due: true,
  suggested_qty: "24",
  last_price: "12.5000",
  currency: "EUR",
  price_po_ref: "PO-7",
};

const FIGURES: TurnaroundFigures = {
  from: "2026-06-01",
  to: "2026-06-30",
  days: 30,
  cogs: "300.0000",
  opening_value: "1000.0000",
  closing_value: "870.0000",
  average_value: "935.0000",
  turns: "0.32",
  days_on_hand: "93.5",
  status: "ok",
};

const bucket = (label: string, qtyText: string, value: string) => ({ label, qty: qtyText, value });
const BUCKETS = [
  bucket("0-30", "30", "400.0000"),
  bucket("31-60", "0", "0.0000"),
  bucket("61-90", "30", "250.0000"),
  bucket("91-180", "0", "0.0000"),
  bucket("over 180", "0", "0.0000"),
];
const AGING: StockAging = {
  as_of: "2026-06-30",
  buckets: BUCKETS,
  row_count: 1,
  truncated: false,
  rows: [
    {
      item_id: ITEM,
      sku: "WID-1",
      item_name: "Widget",
      uom: "EA",
      warehouse_id: MAIN,
      warehouse_code: "MAIN",
      warehouse_name: "Main warehouse",
      qty_on_hand: "60",
      value_on_hand: "650.0000",
      buckets: BUCKETS,
    },
  ],
};

const group = (id: string | null, name: string | null, over = {}) => ({
  item_id: id,
  sku: name ? name.toUpperCase().slice(0, 3) : null,
  item_name: name,
  count: 2,
  average_days: "5.0",
  median_days: "5.0",
  slowest_days: 8,
  declared_lead_time_min_days: null,
  declared_lead_time_max_days: null,
  ...over,
});
const ORDER_CYCLE: CycleReport = {
  from: "2026-06-01",
  to: "2026-06-30",
  status: "ok",
  overall: { count: 4, average_days: "8.8", median_days: "7.0", slowest_days: 19 },
  groups: [group(ITEM, "Widget", { count: 3 }), group(ITEM_2, "Gadget", { count: 1 })],
};
const PO_CYCLE: CycleReport = {
  from: "2026-06-01",
  to: "2026-06-30",
  status: "ok",
  overall: { count: 2, average_days: "5.0", median_days: "5.0", slowest_days: 8 },
  groups: [
    group(ITEM, "Widget", { declared_lead_time_min_days: 7, declared_lead_time_max_days: 10 }),
  ],
};
const NO_CYCLE: CycleReport = {
  from: "2026-06-01",
  to: "2026-06-30",
  status: "not_enough_activity",
  overall: null,
  groups: [],
};

interface Call {
  path: string;
  url: URL;
  payload: Record<string, unknown> | null;
}
let calls: Call[];
let suggestions: (url: URL) => Response;
let figures: (url: URL) => Response;
let aging: () => Response;
let orderCycle: () => Response;
let poCycle: () => Response;
let catalog: () => Response;

const reads = (name: string) => calls.filter((c) => c.path.endsWith(name));

const created = () =>
  json({
    receipt: { state: "SUCCEEDED", result: { po: { po_id: PO_NEW, lifecycle: "DRAFT" } } },
    effects: [],
  });

beforeEach(() => {
  calls = [];
  suggestions = () => ok({ items: [DUE], exceptions: [] } satisfies ReorderSuggestions);
  figures = () => ok(FIGURES);
  aging = () => ok(AGING);
  orderCycle = () => ok(ORDER_CYCLE);
  poCycle = () => ok(PO_CYCLE);
  catalog = () =>
    page([
      {
        catalog_item_id: CATALOG,
        sku: "WID-1",
        label: "Widget",
        description: "",
        item_kind: "GOOD",
        uom_code: "EA",
        status: "ACTIVE",
        row_version: 1,
        hsn_sac: null,
        tax_category: null,
        inv_item_id: ITEM,
        stock_name: "Widget",
        prices: [],
      },
    ]);
  clearWorkspace();
  resolveActiveWorkspace({
    tenant_mappings: [{ tenant_id: TENANT }],
    active_tenant_context: TENANT,
  });
  window.history.replaceState({}, "", "/app/tools/inventory/turnaround");
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "token",
    getTenantId: () => TENANT,
    fetchImpl: vi.fn(async (input: RequestInfo | URL, init: RequestInit = {}) => {
      const url = new URL(String(input));
      const body =
        typeof init.body === "string"
          ? (JSON.parse(init.body) as { payload?: Record<string, unknown> })
          : null;
      calls.push({ path: url.pathname, url, payload: body?.payload ?? null });
      const path = url.pathname;
      if (path.endsWith("/inventory/reorder_suggestions")) return suggestions(url);
      if (path.endsWith("/inventory/turnaround")) return figures(url);
      if (path.endsWith("/inventory/stock_aging")) return aging();
      if (path.endsWith("/sales/order_cycle")) return orderCycle();
      if (path.endsWith("/procurement/po_cycle")) return poCycle();
      if (path.endsWith("/commercial/list_catalog_items")) return catalog();
      if (path.includes("/commands/procurement.po.create")) return created();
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
      if (path.endsWith("/inventory/list_items") || path.includes("/list_stock_items")) {
        return page([]);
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

function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  return render(
    <QueryClientProvider client={client}>
      <TurnaroundPage />
    </QueryClientProvider>,
  );
}

const openTab = (name: string) => userEvent.click(screen.getByRole("radio", { name }));

describe("TurnaroundPage", () => {
  it("opens on what to reorder, one report at a time, each figure in words", async () => {
    mount();
    expect(screen.getByRole("status", { name: "Loading the reorder list" })).toBeTruthy();
    // One report is open; the others are a tile away, not on the page.
    expect(screen.getAllByRole("radio").map((tile) => tile.textContent)).toEqual([
      "Needs reordering",
      "Stock turns",
      "Order to delivery",
      "Purchase order to receipt",
      "Stock by age",
    ]);
    expect(screen.getByRole("radio", { name: "Needs reordering" })).toBeChecked();
    expect(screen.queryByRole("status", { name: "Loading stock turns" })).toBeNull();
    expect(screen.queryByRole("status", { name: "Loading stock by age" })).toBeNull();

    const list = await screen.findByRole("list", { name: "Items to reorder" });
    expect(within(list).getByText("Widget")).toBeTruthy();
    expect(within(list).getByText("WID-1 · Main warehouse")).toBeTruthy();
    expect(within(list).getByText("Order 24 EA")).toBeTruthy();
    expect(within(list).getByText("6 EA")).toBeTruthy();
    expect(within(list).getByText("10 EA")).toBeTruthy();
    expect(
      within(list).getByText("12 on hand, less 2 reserved, less 4 promised to customers."),
    ).toBeTruthy();
    expect(
      within(list).getByText(/Acme Supplies · approved price €12\.50 · lead time 7 days/),
    ).toBeTruthy();
    expect(screen.queryByText("0.32")).toBeNull();

    // The figures of the range, exact and in words.
    await openTab("Stock turns");
    expect(await screen.findByText("0.32")).toBeTruthy();
    expect(screen.getByText("93.5 days")).toBeTruthy();
    expect(screen.getByText("300.00")).toBeTruthy();
    expect(screen.getByText("935.00")).toBeTruthy();
    expect(screen.getByText("2026-06-01 to 2026-06-30")).toBeTruthy();
    expect(screen.queryByRole("list", { name: "Items to reorder" })).toBeNull();

    // The cycles.
    await openTab("Order to delivery");
    expect(
      await screen.findByText(
        "4 lines, 8.8 days on average, 7 days at the median, slowest 19 days.",
      ),
    ).toBeTruthy();
    await openTab("Purchase order to receipt");
    expect(await screen.findByText("7 to 10 days")).toBeTruthy();
    expect(
      screen.getByText("2 lines, 5 days on average, 5 days at the median, slowest 8 days."),
    ).toBeTruthy();

    // The age of the stock, value by bucket and the item's own quantities.
    await openTab("Stock by age");
    const byAge = await screen.findByRole("list", { name: "Stock by age" });
    expect(within(byAge).getByText(/60 EA worth/)).toBeTruthy();
    expect(screen.getAllByText("400.00").length).toBeGreaterThan(0);

    // Names and codes only: no id reaches the page.
    expect(document.body.textContent).not.toMatch(/11111111|22222222|33333333|eeeeeeee/);
    // No page-level primary action: the rows offer secondary actions only.
    expect(screen.queryByRole("button", { name: /^(Save|Create)/ })).toBeNull();
  });

  it("keeps the three filters behind one disclosure that names the current choices", async () => {
    const user = userEvent.setup();
    mount();
    await screen.findByRole("list", { name: "Items to reorder" });
    expect(screen.queryByRole("combobox", { name: "Warehouse" })).toBeNull();
    const filters = screen.getByRole("button", { name: "Filters: Last 30 days" });
    await user.click(filters);
    expect(screen.getByRole("combobox", { name: "Period" })).toBeTruthy();
    expect(screen.getByRole("combobox", { name: "Warehouse" })).toBeTruthy();
    await user.click(screen.getByRole("combobox", { name: "Warehouse" }));
    await user.click(await screen.findByRole("option", { name: "Main warehouse" }));
    expect(
      screen.getByRole("button", { name: "Filters: Last 30 days, Main warehouse" }),
    ).toBeTruthy();
  });

  it("asks the server for the last thirty days and narrows every read by warehouse", async () => {
    const user = userEvent.setup();
    mount();
    await screen.findByRole("list", { name: "Items to reorder" });
    const first = reads("/inventory/turnaround")[0];
    const from = first?.url.searchParams.get("from") ?? "";
    const to = first?.url.searchParams.get("to") ?? "";
    expect(from).toMatch(/^\d{4}-\d{2}-\d{2}$/);
    expect((Date.parse(to) - Date.parse(from)) / 86_400_000 + 1).toBe(30);
    expect(reads("/inventory/reorder_suggestions")[0]?.url.searchParams.get("due_only")).toBe(
      "true",
    );

    await user.click(screen.getByRole("button", { name: /^Filters/ }));
    await user.click(screen.getByRole("combobox", { name: "Warehouse" }));
    await user.click(await screen.findByRole("option", { name: "Main warehouse" }));
    await waitFor(() => {
      const latest = reads("/inventory/turnaround").at(-1);
      expect(latest?.url.searchParams.get("warehouse_id")).toBe(MAIN);
    });
    expect(reads("/sales/order_cycle").at(-1)?.url.searchParams.get("warehouse_id")).toBe(MAIN);
    expect(reads("/procurement/po_cycle").at(-1)?.url.searchParams.get("warehouse_id")).toBe(MAIN);
    expect(reads("/inventory/stock_aging").at(-1)?.url.searchParams.get("warehouse_id")).toBe(MAIN);

    await user.click(screen.getByRole("combobox", { name: "Period" }));
    await user.click(await screen.findByRole("option", { name: "Last 90 days" }));
    await waitFor(() => {
      const latest = reads("/inventory/turnaround").at(-1);
      const a = latest?.url.searchParams.get("from") ?? "";
      const b = latest?.url.searchParams.get("to") ?? "";
      expect((Date.parse(b) - Date.parse(a)) / 86_400_000 + 1).toBe(90);
    });
  });

  it("says not enough activity instead of zero when nothing was sold", async () => {
    figures = () =>
      ok({
        ...FIGURES,
        cogs: "0.0000",
        opening_value: "0.0000",
        closing_value: "0.0000",
        average_value: "0.0000",
        turns: null,
        days_on_hand: null,
        status: "not_enough_activity",
      } satisfies TurnaroundFigures);
    orderCycle = () => ok(NO_CYCLE);
    poCycle = () => ok(NO_CYCLE);
    suggestions = () => ok({ items: [], exceptions: [] } satisfies ReorderSuggestions);
    aging = () => ok({ ...AGING, row_count: 0, rows: [], buckets: [] } satisfies StockAging);
    mount();
    expect(await screen.findByText("Nothing to reorder.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Set a reorder rule" })).toBeTruthy();
    await openTab("Stock turns");
    expect(await screen.findAllByText("Not enough activity")).toHaveLength(2);
    // The only zeros are the two money figures: neither measure reads as zero.
    expect(screen.getAllByText("0.00")).toHaveLength(2);
    await openTab("Order to delivery");
    expect(await screen.findByText("No completed sales lines.")).toBeTruthy();
    await openTab("Purchase order to receipt");
    expect(await screen.findByText("No completed purchase lines.")).toBeTruthy();
    await openTab("Stock by age");
    expect(await screen.findByText("No stock is on hand.")).toBeTruthy();
  });

  it("lists a rule that could not be judged, with what to do, never skipping it", async () => {
    suggestions = () =>
      ok({
        items: [],
        exceptions: [
          {
            item_id: ITEM,
            sku: "WID-1",
            item_name: "Widget",
            warehouse_id: MAIN,
            warehouse_code: "MAIN",
            warehouse_name: "Main warehouse",
            reason: "unit_not_convertible",
            units: ["PALLET"],
          },
        ],
      } satisfies ReorderSuggestions);
    mount();
    const list = await screen.findByRole("list", { name: "Rules that could not be judged" });
    expect(within(list).getByText(/Widget at Main warehouse/)).toBeTruthy();
    expect(within(list).getByText(/is in PALLET, and this item has no conversion/)).toBeTruthy();
  });

  it("shows an inline error for one section with a way to try again, and the rest still load", async () => {
    let fail = true;
    figures = () =>
      fail ? json({ error: { message: "Figures are unavailable." } }, 500) : ok(FIGURES);
    mount();
    expect(await screen.findByRole("list", { name: "Items to reorder" })).toBeTruthy();
    await openTab("Stock turns");
    const alert = await screen.findByText(/Stock turns could not be loaded/);
    fail = false;
    await userEvent.click(
      within(alert.closest("[role=alert]") as HTMLElement).getByRole("button", {
        name: "Try again",
      }),
    );
    expect(await screen.findByText("0.32")).toBeTruthy();
  });

  it("drafts a purchase order from a suggestion: prefilled for review, saved as a draft, nothing sent", async () => {
    const user = userEvent.setup();
    mount();
    await user.click(
      await screen.findByRole("button", {
        name: "Draft purchase order for Widget at Main warehouse",
      }),
    );
    const dialog = await screen.findByRole("dialog", { name: "New purchase order" });
    // The catalog entry of the stock item was looked up by its code.
    expect(reads("/commercial/list_catalog_items")[0]?.url.searchParams.get("q")).toBe("WID-1");
    expect(within(dialog).getByText("For Widget at Main warehouse")).toBeTruthy();
    // The vendor, the quantity, the unit and the approved price are filled in.
    expect(within(dialog).getByText("Acme Supplies")).toBeTruthy();
    expect((within(dialog).getByLabelText(/^Quantity/) as HTMLInputElement).value).toBe("24");
    expect((within(dialog).getByLabelText(/^Unit$/) as HTMLInputElement).value).toBe("EA");
    expect((within(dialog).getByLabelText(/^Unit price/) as HTMLInputElement).value).toBe("12.5");
    expect((within(dialog).getByLabelText(/^Description/) as HTMLInputElement).value).toBe(
      "Widget",
    );
    expect(within(dialog).getByText("Tracked in stock")).toBeTruthy();

    await user.click(within(dialog).getByRole("button", { name: "Create order" }));
    await waitFor(() =>
      expect(calls.filter((c) => c.path.includes("/commands/procurement.po.create"))).toHaveLength(
        1,
      ),
    );
    const sent = calls.find((c) => c.path.includes("/commands/procurement.po.create"));
    expect(sent?.payload).toMatchObject({
      book_id: BOOK,
      party_id: VENDOR,
      currency: "EUR",
      lines: [
        {
          line_kind: "GOODS",
          description: "Widget",
          catalog_item_id: CATALOG,
          uom_code: "EA",
          ordered_qty: "24",
          unit_price: "12.5",
          account_id: null,
        },
      ],
    });
    // It saves a draft only: nothing submits or approves it.
    expect(calls.some((c) => c.path.includes("procurement.po.submit"))).toBe(false);
    await waitFor(() => expect(window.location.pathname).toContain(PO_NEW));
  });

  it("explains an item that is not in the item list instead of opening an empty order", async () => {
    catalog = () => page([]);
    const user = userEvent.setup();
    mount();
    await user.click(
      await screen.findByRole("button", {
        name: "Draft purchase order for Widget at Main warehouse",
      }),
    );
    expect(
      await screen.findByText(/is not in your item list as an active stock item/),
    ).toBeTruthy();
    expect(screen.queryByRole("dialog")).toBeNull();
  });
});
