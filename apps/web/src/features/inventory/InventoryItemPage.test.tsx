import { cleanup, render, screen, waitFor } from "@testing-library/react";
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

beforeEach(() => {
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "test",
    getTenantId: () => "inventory-item-tenant",
    fetchImpl: vi.fn(async (input) => {
      const path = new URL(String(input)).pathname;
      if (path.endsWith("/context/active_primary_book")) return ok(BOOK_ID);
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
