//! Typed calls for stock setup (inventory spec S1): warehouses, their
//! locations, the account and costing defaults, and the setup commands. Like
//! the rest of the suite client, each command sends the flat payload the
//! server decodes, and money and quantities stay exact decimal text.

import type { CallOptions, JsonRecord } from "@finops/api-client";

import {
  command,
  failureMessage,
  read,
  readPage,
  resultOf,
  succeeded,
  suiteKeys,
  type Page,
} from "../suite/api";

export interface WarehouseRow {
  warehouse_id: string;
  code: string;
  name: string;
  lifecycle: "ACTIVE" | "INACTIVE";
  row_version: number;
  location_count: number;
  /** Exact money text with four decimals, for example "1250.0000". */
  on_hand_value: string;
}

export interface LocationRow {
  location_id: string;
  warehouse_id: string;
  warehouse_code: string;
  warehouse_name: string;
  code: string;
  is_default: boolean;
  lifecycle: "ACTIVE" | "INACTIVE";
  row_version: number;
}

export interface StockAccount {
  account_id: string;
  account_number: string;
  account_name: string;
}

export interface StockDefaults {
  book_id: string;
  /** `null` for a role the workspace has not mapped: the app never guesses. */
  accounts: {
    inventory: StockAccount | null;
    cogs: StockAccount | null;
    stock_adjustment: StockAccount | null;
    grni: StockAccount | null;
  };
  /** `null` until a costing method has been chosen for the book. */
  costing_policy: {
    policy_id: string;
    method: string;
    version: number;
    effective_from: string;
  } | null;
}

export const stockKeys = {
  warehouses: (lifecycle?: string) =>
    [...suiteKeys.root(), "warehouses", lifecycle ?? "any"] as const,
  locations: () => [...suiteKeys.root(), "locations"] as const,
  defaults: (bookId: string | null) => [...suiteKeys.root(), "stock-defaults", bookId] as const,
};

export function listWarehouses(
  params: { lifecycle?: "ACTIVE" | "INACTIVE" | "ANY"; limit?: number; cursor?: string } = {},
  options: CallOptions = {},
): Promise<Page<WarehouseRow>> {
  return readPage<WarehouseRow>("inventory", "list_warehouses", params, options);
}

export function listLocations(
  params: { warehouse_id?: string; limit?: number; cursor?: string } = {},
  options: CallOptions = {},
): Promise<Page<LocationRow>> {
  return readPage<LocationRow>("inventory", "list_locations", params, options);
}

export function getStockDefaults(
  bookId: string,
  options: CallOptions = {},
): Promise<StockDefaults> {
  return read<StockDefaults>("inventory", "stock_defaults", {}, options, bookId);
}

async function run(
  operation: string,
  payload: JsonRecord,
  key: string,
  bookId?: string | null,
): Promise<Record<string, unknown>> {
  const result = await command(operation, payload, key, {}, bookId);
  if (!succeeded(result)) throw new Error(failureMessage(result));
  return resultOf(result);
}

/** `inventory.warehouse.create`: also creates the warehouse's default location. */
export async function createWarehouse(
  input: { code: string; name: string },
  attemptKey: string,
): Promise<{ warehouse_id: string }> {
  const out = await run("inventory.warehouse.create", { ...input }, attemptKey);
  return { warehouse_id: String(out.warehouse_id ?? "") };
}

/** `inventory.location.create`: a non-default location inside a warehouse. */
export async function createLocation(
  input: { warehouse_id: string; code: string },
  attemptKey: string,
): Promise<{ location_id: string }> {
  const out = await run("inventory.location.create", { ...input }, attemptKey);
  return { location_id: String(out.location_id ?? "") };
}

/** `inventory.warehouse.deactivate`: terminal, refused while it holds stock or
 * has a transfer in transit. */
export async function deactivateWarehouse(warehouseId: string, attemptKey: string): Promise<void> {
  await run("inventory.warehouse.deactivate", { warehouse_id: warehouseId }, attemptKey);
}

export interface StockItemInput {
  sku: string;
  name: string;
  base_uom: string;
  inventory_account_id: string;
  cogs_account_id: string;
  adjustment_account_id: string;
}

/** `inventory.item.create`: the same SKU and details under a repeated attempt
 * return the stock item that already exists, so a retry converges. */
export async function createStockItem(
  input: StockItemInput,
  attemptKey: string,
): Promise<{ item_id: string }> {
  const out = await run("inventory.item.create", { ...input }, attemptKey);
  return { item_id: String(out.item_id ?? "") };
}

/** `inventory.costing_policy.set`: how stock in this book is valued. */
export async function chooseCostingMethod(
  input: { book_id: string; method: string; effective_from: string },
  attemptKey: string,
): Promise<void> {
  await run("inventory.costing_policy.set", { ...input }, attemptKey, input.book_id);
}
