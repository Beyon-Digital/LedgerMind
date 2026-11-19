import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import { InventoryItemPage } from "./InventoryItemPage";

const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });
const ok = (data: unknown) => json({ ok: true, data });

const ITEM_ID = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const BOOK_ID = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee";
const STOCK = "11111111-1111-4111-8111-111111111111";
const COGS = "22222222-2222-4222-8222-222222222222";

let client: QueryClient;
let balanceRows: unknown[];
let sent: Array<{ op: string; payload: Record<string, unknown> }>;

const WAREHOUSE = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
const LOCATION = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";

beforeEach(() => {
  balanceRows = [];
  sent = [];
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "test",
    getTenantId: () => "inventory-item-tenant",
    fetchImpl: vi.fn(async (input, init?: RequestInit) => {
      const path = new URL(String(input)).pathname;
      if (path.includes("/commands/")) {
        const body = JSON.parse(String(init?.body ?? "{}")) as { payload: Record<string, unknown> };
        sent.push({ op: path.split("/commands/")[1] ?? "", payload: body.payload });
        return json({
          receipt: {
            state: "SUCCEEDED",
            result: {
              movement: { qty_delta: "5", value_delta: "50.0000" },
              balance: { qty_physical: "15", value: "150.0000" },
            },
          },
          effects: [],
        });
      }
      if (path.endsWith("/context/active_primary_book")) return ok(BOOK_ID);
      if (path.endsWith("/inventory/list_balances"))
        return ok({ items: balanceRows, next_cursor: null });
      if (path.endsWith("/inventory/list_warehouses"))
        return ok({
          items: [
            {
              warehouse_id: WAREHOUSE,
              code: "MAIN",
              name: "Main warehouse",
              lifecycle: "ACTIVE",
              row_version: 0,
              location_count: 1,
              on_hand_value: "100.0000",
            },
          ],
          next_cursor: null,
        });
      if (path.endsWith("/inventory/list_locations"))
        return ok({
          items: [
            {
              location_id: LOCATION,
              warehouse_id: WAREHOUSE,
              warehouse_code: "MAIN",
              warehouse_name: "Main warehouse",
              code: "MAIN",
              is_default: true,
              lifecycle: "ACTIVE",
              row_version: 0,
            },
          ],
          next_cursor: null,
        });
      if (path.endsWith("/inventory/stock_defaults"))
        return ok({
          book_id: BOOK_ID,
          accounts: {
            inventory: null,
            cogs: null,
            stock_adjustment: null,
            grni: { account_id: "g", account_number: "2999", account_name: "GRNI" },
          },
          costing_policy: {
            policy_id: "p",
            method: "WEIGHTED_AVERAGE",
            version: 1,
            effective_from: "2026-01-01",
          },
        });
      if (path.endsWith("/inventory/get_item"))
        return ok({
          item_id: ITEM_ID,
          sku: "WID-001",
          name: "Blue widget",
          base_uom: "EA",
          stock_policy: "TRACKED",
          inventory_account_id: STOCK,
          cogs_account_id: COGS,
          adjustment_account_id: null,
          lifecycle: "ACTIVE",
        });
      if (path.endsWith("/core/accounts"))
        return ok({
          items: [
            {
              id: STOCK,
              account_number: "1400",
              account_name: "Inventory",
              account_type: "ASSET",
              is_active: true,
              balance: "0.0000",
            },
            {
              id: COGS,
              account_number: "5000",
              account_name: "Cost of goods sold",
              account_type: "EXPENSE",
              is_active: true,
              balance: "0.0000",
            },
          ],
          next_cursor: null,
        });
      return ok({ items: [], next_cursor: null });
    }),
  });
  client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
});
afterEach(() => {
  cleanup();
  client.clear();
  resetClientEnvironment();
});

it("shows the item's account names and never an identifier", async () => {
  render(
    <QueryClientProvider client={client}>
      <InventoryItemPage id={ITEM_ID} />
    </QueryClientProvider>,
  );
  expect(await screen.findByText("1400 Inventory")).toBeInTheDocument();
  expect(screen.getByText("5000 Cost of goods sold")).toBeInTheDocument();
  expect(screen.getByRole("heading", { name: /WID-001/ })).toBeInTheDocument();
  await waitFor(() => expect(document.body.textContent).not.toMatch(/aaaaaaaa|11111111|22222222/));
});

const stockedBalance = () => [
  {
    item_id: ITEM_ID,
    warehouse_id: WAREHOUSE,
    location_id: LOCATION,
    entity_id: "entity",
    qty_physical: "10",
    qty_reserved: "0",
    unit_cost: "10.00000000",
    value: "100.0000",
    last_movement_seq: 1,
    row_version: 4,
  },
];

function view() {
  return render(
    <QueryClientProvider client={client}>
      <InventoryItemPage id={ITEM_ID} />
    </QueryClientProvider>,
  );
}

it("offers a count and a receipt for an item with no stock, and nothing that needs stock", async () => {
  view();
  expect(await screen.findByRole("button", { name: "Receive stock" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Count stock" })).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Move stock" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Write off" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Revalue" })).toBeNull();
});

it("offers moving, revaluing and writing off where there is stock", async () => {
  balanceRows = stockedBalance();
  view();
  expect(await screen.findByRole("button", { name: "Move stock" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Revalue" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Write off" })).toBeInTheDocument();
});

it("receives stock from the item page and says what the server recorded", async () => {
  view();
  await userEvent.click(await screen.findByRole("button", { name: "Receive stock" }));
  const dialog = await screen.findByRole("dialog");
  await userEvent.type(await screen.findByLabelText(/^Quantity/), "5");
  await userEvent.type(screen.getByLabelText(/^Cost of one/), "10");
  await userEvent.click(
    (await screen.findAllByRole("button", { name: "Receive stock" })).find((b) =>
      dialog.contains(b),
    ) as HTMLElement,
  );
  await waitFor(() => expect(sent).toHaveLength(1));
  expect(sent[0]?.op).toBe("inventory.receipt");
  expect(
    await screen.findByText("Received 5 EA of Blue widget. On hand is now 15 EA, worth 150.0000."),
  ).toBeInTheDocument();
  expect(screen.queryByRole("dialog")).toBeNull();
});
