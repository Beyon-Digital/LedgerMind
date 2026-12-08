import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import { InventoryPage } from "./InventoryPage";

const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });
const page = (items: unknown[], next_cursor: string | null = null) =>
  json({ ok: true, data: { items, next_cursor } });

const WIDGET = {
  item_id: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
  sku: "WID-001",
  name: "Blue widget",
  base_uom: "EA",
  lifecycle: "ACTIVE",
  qty_on_hand: "12.0000",
  qty_reserved: "2.0000",
  stock_value: "480.0000",
};
const GADGET = {
  ...WIDGET,
  item_id: "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
  sku: "GAD-002",
  name: "Red gadget",
  qty_on_hand: "3.0000",
  stock_value: "90.0000",
};

let client: QueryClient;
let requests: URL[];
let handler: (url: URL) => Response;

beforeEach(() => {
  requests = [];
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "test",
    getTenantId: () => "inventory-tenant",
    fetchImpl: vi.fn(async (input) => {
      const url = new URL(String(input));
      requests.push(url);
      return handler(url);
    }),
  });
  client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  window.history.pushState({}, "", "/app/tools/inventory");
});
afterEach(() => {
  cleanup();
  client.clear();
  resetClientEnvironment();
});

const view = () =>
  render(
    <QueryClientProvider client={client}>
      <InventoryPage />
    </QueryClientProvider>,
  );

const listItems = (url: URL) => {
  const q = url.searchParams.get("q");
  const all = [WIDGET, GADGET];
  const items = q ? all.filter((i) => i.name.toLowerCase().includes(q.toLowerCase())) : all;
  return page(items);
};

it("lists items with SKU, name, quantities, unit and stock value, and never asks for an id", async () => {
  handler = (url) => (url.pathname.endsWith("/inventory/list_items") ? listItems(url) : page([]));
  view();

  const link = await screen.findByRole("link", { name: "Blue widget" });
  expect(link).toHaveAttribute(
    "href",
    "/app/tools/inventory/items/aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
  );
  const row = link.closest("tr")!;
  expect(within(row).getByText("WID-001")).toBeInTheDocument();
  expect(within(row).getByText("12.0000")).toBeInTheDocument();
  expect(within(row).getByText("2.0000")).toBeInTheDocument();
  expect(within(row).getByText("EA")).toBeInTheDocument();
  expect(within(row).getByText("480.00")).toBeInTheDocument();
  expect(screen.queryByPlaceholderText(/uuid/i)).toBeNull();
});

it("searches by name or SKU with a debounce", async () => {
  handler = (url) => (url.pathname.endsWith("/inventory/list_items") ? listItems(url) : page([]));
  view();
  await screen.findByRole("link", { name: "Blue widget" });

  await userEvent.type(screen.getByRole("searchbox", { name: /search items/i }), "gadget");
  expect(await screen.findByRole("link", { name: "Red gadget" })).toBeInTheDocument();
  await waitFor(() => expect(screen.queryByRole("link", { name: "Blue widget" })).toBeNull());
  const searched = requests.filter((r) => r.searchParams.get("q"));
  // One request for the settled term, not one per keystroke.
  expect(searched).toHaveLength(1);
  expect(searched[0]!.searchParams.get("q")).toBe("gadget");
});

it("shows an empty state for a search with no match and clears it", async () => {
  handler = (url) => (url.pathname.endsWith("/inventory/list_items") ? listItems(url) : page([]));
  view();
  await screen.findByRole("link", { name: "Blue widget" });
  await userEvent.type(screen.getByRole("searchbox", { name: /search items/i }), "zzz");
  expect(await screen.findByText(/No items match/)).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Clear search" }));
  expect(await screen.findByRole("link", { name: "Blue widget" })).toBeInTheDocument();
});

it("shows an inline error with a retry when items cannot load", async () => {
  let fail = true;
  handler = (url) =>
    url.pathname.endsWith("/inventory/list_items")
      ? fail
        ? json({ error: { message: "Inventory is unavailable." } }, 500)
        : listItems(url)
      : page([]);
  view();
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("Couldn’t load items.");
  fail = false;
  await userEvent.click(within(alert).getByRole("button", { name: "Try again" }));
  expect(await screen.findByRole("link", { name: "Blue widget" })).toBeInTheDocument();
});

it("picks an item by name for movements and shows names instead of shortened ids", async () => {
  handler = (url) => {
    if (url.pathname.endsWith("/inventory/list_items")) return listItems(url);
    if (url.pathname.endsWith("/inventory/list_movements"))
      return page([
        {
          movement_id: "m1",
          seq: 1,
          item_id: GADGET.item_id,
          warehouse_id: "cccccccc-cccc-4ccc-8ccc-cccccccccccc",
          location_id: null,
          kind: "RECEIPT",
          qty_delta: "3.0000",
          qty_after: "3.0000",
          value_delta: "90.0000",
          journal_id: "dddddddd-dddd-4ddd-8ddd-dddddddddddd",
          accounting_date: "2026-10-01",
        },
      ]);
    return page([]);
  };
  view();
  await userEvent.click(screen.getByRole("radio", { name: "Movements" }));
  expect(screen.getByText("Choose an item.")).toBeInTheDocument();
  expect(requests.some((r) => r.pathname.endsWith("/inventory/list_movements"))).toBe(false);

  await userEvent.click(screen.getByRole("combobox", { name: "Item" }));
  await userEvent.click(await screen.findByText("Red gadget"));

  await waitFor(() =>
    expect(requests.find((r) => r.pathname.endsWith("/inventory/list_movements"))).toBeDefined(),
  );
  const movements = requests.find((r) => r.pathname.endsWith("/inventory/list_movements"))!;
  expect(movements.searchParams.get("item_id")).toBe(GADGET.item_id);
  expect(await screen.findByText("Receipt")).toBeInTheDocument();
  expect(screen.getByRole("combobox", { name: "Item" })).toHaveTextContent("Red gadget");
  expect(document.body.textContent).not.toMatch(/dddddddd|cccccccc|aaaaaaaa|bbbbbbbb/);
});

it("labels balances with the item name and a plain warehouse label", async () => {
  handler = (url) => {
    if (url.pathname.endsWith("/inventory/list_items")) return listItems(url);
    if (url.pathname.endsWith("/inventory/list_balances"))
      return page([
        {
          item_id: WIDGET.item_id,
          warehouse_id: "cccccccc-cccc-4ccc-8ccc-cccccccccccc",
          location_id: null,
          qty_physical: "12.0000",
          qty_reserved: "2.0000",
          unit_cost: "40.0000",
          value: "480.0000",
          last_movement_seq: 4,
        },
      ]);
    return page([]);
  };
  view();
  await userEvent.click(screen.getByRole("radio", { name: "Balances" }));
  expect(await screen.findByText("Blue widget")).toBeInTheDocument();
  expect(screen.getAllByText("Warehouse").length).toBeGreaterThan(1);
  expect(document.body.textContent).not.toMatch(/aaaaaaaa|cccccccc/);
});

it("shows each warehouse by its name in balances and transfers", async () => {
  const north = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
  const south = "dddddddd-dddd-4ddd-8ddd-dddddddddddd";
  const warehouse = (id: string, code: string, name: string) => ({
    warehouse_id: id,
    code,
    name,
    lifecycle: "ACTIVE",
    row_version: 0,
    location_count: 1,
    on_hand_value: "0.0000",
  });
  handler = (url) => {
    if (url.pathname.endsWith("/inventory/list_items")) return listItems(url);
    if (url.pathname.endsWith("/inventory/list_warehouses"))
      return page([warehouse(north, "N", "North depot"), warehouse(south, "S", "South depot")]);
    if (url.pathname.endsWith("/inventory/list_balances"))
      return page([
        {
          item_id: WIDGET.item_id,
          warehouse_id: north,
          location_id: null,
          qty_physical: "12.0000",
          qty_reserved: "2.0000",
          unit_cost: "40.0000",
          value: "480.0000",
          last_movement_seq: 4,
        },
      ]);
    if (url.pathname.endsWith("/inventory/list_transfers"))
      return page([
        {
          transfer_id: "t1",
          item_id: WIDGET.item_id,
          from_warehouse_id: north,
          to_warehouse_id: south,
          qty_shipped: "3.0000",
          qty_received: "0.0000",
          qty_returned: "0.0000",
          state: "IN_TRANSIT",
          dispatch_date: "2026-11-01",
        },
      ]);
    return page([]);
  };
  view();
  await userEvent.click(screen.getByRole("radio", { name: "Balances" }));
  expect(await screen.findByText("North depot")).toBeInTheDocument();
  await userEvent.click(screen.getByRole("radio", { name: "Transfers" }));
  expect(await screen.findByText("South depot")).toBeInTheDocument();
  expect(screen.getByText("North depot")).toBeInTheDocument();
  expect(document.body.textContent).not.toMatch(/cccccccc|dddddddd/);
});

it("receives or moves stock from the page, and lists what is in transit with its actions", async () => {
  const north = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
  const south = "dddddddd-dddd-4ddd-8ddd-dddddddddddd";
  handler = (url) => {
    if (url.pathname.endsWith("/inventory/list_items")) return listItems(url);
    if (url.pathname.endsWith("/inventory/list_warehouses"))
      return page([
        { warehouse_id: north, code: "N", name: "North depot", lifecycle: "ACTIVE" },
        { warehouse_id: south, code: "S", name: "South depot", lifecycle: "ACTIVE" },
      ]);
    if (url.pathname.endsWith("/inventory/list_transfers"))
      return page([
        {
          transfer_id: "t1",
          item_id: WIDGET.item_id,
          from_warehouse_id: north,
          to_warehouse_id: south,
          qty_shipped: "3.0000",
          qty_received: "1.0000",
          qty_returned: "0.0000",
          state: "IN_TRANSIT",
          dispatch_date: "2026-11-01",
        },
      ]);
    return page([]);
  };
  view();
  expect(screen.getByRole("button", { name: "Receive stock" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Move stock" })).toBeInTheDocument();

  await userEvent.click(screen.getByRole("button", { name: "Receive stock" }));
  expect(await screen.findByRole("heading", { name: "Receive stock" })).toBeInTheDocument();
  // The item is chosen by name or SKU inside the dialog, never by id.
  expect(screen.getByText("Item")).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());

  await userEvent.click(screen.getByRole("radio", { name: "Transfers" }));
  const list = await screen.findByRole("list", { name: "Transfers in transit" });
  expect(within(list).getByText(/of Blue widget/)).toBeInTheDocument();
  expect(within(list).getByText(/North depot to South depot/)).toBeInTheDocument();
  expect(within(list).getByRole("button", { name: /^Receive Blue widget/ })).toBeInTheDocument();
  expect(
    within(list).getByRole("button", { name: /^Cancel the transfer of Blue widget/ }),
  ).toBeInTheDocument();
});
