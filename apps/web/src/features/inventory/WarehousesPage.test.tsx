import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import type { LocationRow, StockDefaults, WarehouseRow } from "./stockApi";
import { WarehousesPage } from "./WarehousesPage";

const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });
const ok = (data: unknown) => json({ ok: true, data });
const page = (items: unknown[]) => ok({ items, next_cursor: null });

const BOOK = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee";
const MAIN_ID = "11111111-1111-4111-8111-111111111111";
const OLD_ID = "22222222-2222-4222-8222-222222222222";

const MAIN: WarehouseRow = {
  warehouse_id: MAIN_ID,
  code: "MAIN",
  name: "Main warehouse",
  lifecycle: "ACTIVE",
  row_version: 0,
  location_count: 2,
  on_hand_value: "1250.0000",
};
const OLD: WarehouseRow = {
  warehouse_id: OLD_ID,
  code: "OLD",
  name: "Old depot",
  lifecycle: "INACTIVE",
  row_version: 1,
  location_count: 1,
  on_hand_value: "0.0000",
};
const LOCATIONS: LocationRow[] = [
  {
    location_id: "33333333-3333-4333-8333-333333333333",
    warehouse_id: MAIN_ID,
    warehouse_code: "MAIN",
    warehouse_name: "Main warehouse",
    code: "BIN-A1",
    is_default: false,
    lifecycle: "ACTIVE",
    row_version: 0,
  },
  {
    location_id: "44444444-4444-4444-8444-444444444444",
    warehouse_id: MAIN_ID,
    warehouse_code: "MAIN",
    warehouse_name: "Main warehouse",
    code: "MAIN",
    is_default: true,
    lifecycle: "ACTIVE",
    row_version: 0,
  },
];
const POLICY: StockDefaults["costing_policy"] = {
  policy_id: "55555555-5555-4555-8555-555555555555",
  method: "WEIGHTED_AVERAGE",
  version: 1,
  effective_from: "2026-01-01",
};

const defaults = (policy: StockDefaults["costing_policy"]): StockDefaults => ({
  book_id: BOOK,
  accounts: { inventory: null, cogs: null, stock_adjustment: null, grni: null },
  costing_policy: policy,
});

interface Sent {
  op: string;
  payload: Record<string, unknown>;
}
let sent: Sent[];
let warehouses: () => Response;
let stockDefaults: StockDefaults;
let commandReply: (op: string) => Response;

const succeeded = (result: Record<string, unknown> = {}) =>
  json({ receipt: { state: "SUCCEEDED", result }, effects: [] });
const refused = (reason: string) =>
  json({
    receipt: { state: "DENIED", error_code: "FORBIDDEN", error_reason: reason },
    effects: [],
  });

beforeEach(() => {
  sent = [];
  warehouses = () => page([MAIN, OLD]);
  stockDefaults = defaults(POLICY);
  commandReply = () => succeeded();
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "token",
    getTenantId: () => "tenant-1",
    fetchImpl: vi.fn(async (input: RequestInfo | URL, init: RequestInit = {}) => {
      const url = new URL(String(input));
      if (url.pathname.includes("/commands/")) {
        const op = url.pathname.split("/commands/")[1] ?? "";
        const body = JSON.parse(String(init.body ?? "{}")) as { payload: Record<string, unknown> };
        sent.push({ op, payload: body.payload });
        return commandReply(op);
      }
      if (url.pathname.endsWith("/context/active_primary_book")) return ok(BOOK);
      if (url.pathname.endsWith("/inventory/list_warehouses")) return warehouses();
      if (url.pathname.endsWith("/inventory/list_locations")) return page(LOCATIONS);
      if (url.pathname.endsWith("/inventory/stock_defaults")) return ok(stockDefaults);
      throw new Error(`Unexpected call: ${url.pathname}`);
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
      <WarehousesPage />
    </QueryClientProvider>,
  );
}

describe("WarehousesPage", () => {
  it("shows a loading state, then each warehouse by name with its code, locations, value and status", async () => {
    mount();
    expect(screen.getByRole("status", { name: "Loading warehouses" })).toBeTruthy();
    expect(await screen.findByText("Main warehouse")).toBeTruthy();
    expect(screen.getByText(/MAIN · 2 locations · On hand/)).toBeTruthy();
    expect(screen.getByText("1250.0000")).toBeTruthy();
    expect(screen.getByText("Active")).toBeTruthy();
    expect(screen.getByText("Old depot")).toBeTruthy();
    expect(screen.getByText("Inactive")).toBeTruthy();
    const locations = screen.getByRole("list", { name: "Locations in Main warehouse" });
    expect(within(locations).getByText("MAIN (default)")).toBeTruthy();
    expect(within(locations).getByText("BIN-A1")).toBeTruthy();
    // Names and codes only: no id reaches the page.
    expect(document.body.textContent).not.toMatch(/11111111|22222222|33333333|eeeeeeee/);
    // One primary action in the view.
    expect(screen.getAllByRole("button", { name: "New warehouse" })).toHaveLength(1);
  });

  it("offers no actions on an inactive warehouse", async () => {
    mount();
    await screen.findByText("Old depot");
    expect(screen.queryByRole("button", { name: "Deactivate Old depot" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Add a location to Old depot" })).toBeNull();
    expect(screen.getByRole("button", { name: "Deactivate Main warehouse" })).toBeTruthy();
  });

  it("explains an empty list in one sentence with one action", async () => {
    warehouses = () => page([]);
    mount();
    expect(
      await screen.findByText("No warehouses yet. Create one to start recording stock."),
    ).toBeTruthy();
    expect(screen.getAllByRole("button", { name: "New warehouse" })).toHaveLength(1);
  });

  it("shows an inline error with a way to try again", async () => {
    let fail = true;
    warehouses = () =>
      fail ? json({ error: { message: "Inventory is unavailable." } }, 500) : page([MAIN]);
    mount();
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toMatch(/./);
    fail = false;
    await userEvent.click(within(alert).getByRole("button", { name: "Try again" }));
    expect(await screen.findByText("Main warehouse")).toBeTruthy();
  });

  it("checks the form before sending, then creates the warehouse", async () => {
    const user = userEvent.setup();
    mount();
    await screen.findByText("Main warehouse");
    await user.click(screen.getByRole("button", { name: "New warehouse" }));
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Create warehouse" }));
    expect(await within(dialog).findByText("Enter a code.")).toBeTruthy();
    expect(within(dialog).getByText("Enter a name.")).toBeTruthy();
    expect(sent).toHaveLength(0);
    await user.type(within(dialog).getByLabelText(/^Code/), "north");
    await user.type(within(dialog).getByLabelText(/^Name/), "North depot");
    await user.click(within(dialog).getByRole("button", { name: "Create warehouse" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]).toEqual({
      op: "inventory.warehouse.create",
      payload: { code: "north", name: "North depot" },
    });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("says a reused code in words", async () => {
    commandReply = () => refused("command:inv_warehouses:MAIN");
    const user = userEvent.setup();
    mount();
    await screen.findByText("Main warehouse");
    await user.click(screen.getByRole("button", { name: "New warehouse" }));
    const dialog = await screen.findByRole("dialog");
    await user.type(within(dialog).getByLabelText(/^Code/), "main");
    await user.type(within(dialog).getByLabelText(/^Name/), "Another");
    await user.click(within(dialog).getByRole("button", { name: "Create warehouse" }));
    expect(await within(dialog).findByText(/already exists under a different name/)).toBeTruthy();
    expect(dialog.textContent).not.toMatch(/inv_warehouses/);
  });

  it("adds a location to the chosen warehouse", async () => {
    const user = userEvent.setup();
    mount();
    await screen.findByText("Main warehouse");
    await user.click(screen.getByRole("button", { name: "Add a location to Main warehouse" }));
    const dialog = await screen.findByRole("dialog");
    expect(
      within(dialog).getByRole("heading", { name: "Add a location to Main warehouse" }),
    ).toBeTruthy();
    await user.type(within(dialog).getByLabelText(/^Code/), "BIN-B2");
    await user.click(within(dialog).getByRole("button", { name: "Add location" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]).toEqual({
      op: "inventory.location.create",
      payload: { warehouse_id: MAIN_ID, code: "BIN-B2" },
    });
  });

  it("asks before deactivating, names the warehouse and fills only the final button with danger", async () => {
    const user = userEvent.setup();
    mount();
    await screen.findByText("Main warehouse");
    const trigger = screen.getByRole("button", { name: "Deactivate Main warehouse" });
    expect(trigger.className).toMatch(/text-danger/);
    expect(trigger.className).not.toMatch(/bg-danger/);
    await user.click(trigger);
    const dialog = await screen.findByRole("dialog");
    expect(
      within(dialog).getByRole("heading", { name: "Deactivate Main warehouse?" }),
    ).toBeTruthy();
    expect(within(dialog).getByText(/This cannot be undone/)).toBeTruthy();
    const confirm = within(dialog).getByRole("button", { name: "Deactivate warehouse" });
    expect(confirm.className).toMatch(/bg-danger/);
    expect(sent).toHaveLength(0);
    await user.click(confirm);
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]).toEqual({
      op: "inventory.warehouse.deactivate",
      payload: { warehouse_id: MAIN_ID },
    });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("can be cancelled without sending anything", async () => {
    const user = userEvent.setup();
    mount();
    await screen.findByText("Main warehouse");
    await user.click(screen.getByRole("button", { name: "Deactivate Main warehouse" }));
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(sent).toHaveLength(0);
  });

  it("says why a warehouse with stock cannot be deactivated, and keeps the dialog open", async () => {
    commandReply = () => refused("command:warehouse_has_stock");
    const user = userEvent.setup();
    mount();
    await screen.findByText("Main warehouse");
    await user.click(screen.getByRole("button", { name: "Deactivate Main warehouse" }));
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Deactivate warehouse" }));
    const alert = await within(dialog).findByRole("alert");
    expect(alert.textContent).toMatch(/still holds stock/);
    expect(alert.textContent).toMatch(/Move it to another warehouse or write it off/);
    expect(dialog.textContent).not.toMatch(/warehouse_has_stock/);
  });

  it("says why a warehouse with a transfer in transit cannot be deactivated", async () => {
    commandReply = () => refused("command:warehouse_has_transit");
    const user = userEvent.setup();
    mount();
    await screen.findByText("Main warehouse");
    await user.click(screen.getByRole("button", { name: "Deactivate Main warehouse" }));
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Deactivate warehouse" }));
    expect((await within(dialog).findByRole("alert")).textContent).toMatch(/still in transit/);
  });
});

describe("the costing method chooser", () => {
  it("shows the chosen method and no chooser once one is active", async () => {
    mount();
    await screen.findByText("Main warehouse");
    expect(await screen.findByText(/Stock is valued by weighted average/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Set costing method" })).toBeNull();
  });

  it("asks for a method when none is chosen, and sets it for the book", async () => {
    stockDefaults = defaults(null);
    const user = userEvent.setup();
    mount();
    expect(await screen.findByText("Choose how stock is valued")).toBeTruthy();
    expect(screen.getByRole("combobox", { name: "Costing method" }).textContent).toMatch(
      /Weighted average/,
    );
    await user.click(screen.getByRole("button", { name: "Set costing method" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.op).toBe("inventory.costing_policy.set");
    expect(sent[0]?.payload).toMatchObject({ book_id: BOOK, method: "WEIGHTED_AVERAGE" });
    expect(String(sent[0]?.payload.effective_from)).toMatch(/^\d{4}-\d{2}-\d{2}$/);
  });
});
