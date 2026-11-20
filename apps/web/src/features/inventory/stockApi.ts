//! Typed calls for stock setup (inventory spec S1): warehouses, their
//! locations, the account and costing defaults, and the setup commands. Like
//! the rest of the suite client, each command sends the flat payload the
//! server decodes, and money and quantities stay exact decimal text.

import {
  ApiError,
  type CallOptions,
  type ExecutionResult,
  type JsonRecord,
} from "@finops/api-client";

import { OutcomeUnknownError } from "./errors";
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
  locationsOf: (warehouseId: string | null) =>
    [...suiteKeys.root(), "locations", warehouseId ?? "none"] as const,
  balance: (itemId: string | null, warehouseId: string | null) =>
    [...suiteKeys.root(), "stock-balance", itemId ?? "none", warehouseId ?? "none"] as const,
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

/** A movement command. When the command could not be delivered or answered and
 * its recorded outcome could not be read either (a lost connection or a server
 * error), whether it was recorded is not known, which is not a refusal: the
 * caller keeps its idempotency key so that submitting again cannot record it
 * twice. A refusal the server recorded, or a request it rejected, is final. */
export async function runMovement(
  operation: string,
  payload: JsonRecord,
  key: string,
  bookId?: string | null,
): Promise<Record<string, unknown>> {
  let result: ExecutionResult;
  try {
    result = await command(operation, payload, key, {}, bookId);
  } catch (reason) {
    const rejected = reason instanceof ApiError && reason.status >= 400 && reason.status < 500;
    throw rejected ? reason : new OutcomeUnknownError(reason);
  }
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

// ---------------------------------------------------------------------------
// Stock movements (inventory spec S2): receive, count, write off or revalue,
// and move stock between warehouses. Quantities and money are decimal text.
// ---------------------------------------------------------------------------

/** What the server records for the stock after a movement: its own result,
 * shown to the person once the command has succeeded. */
export interface MovementResult {
  /** On-hand quantity after the movement, plain decimal text. */
  quantity: string;
  /** Stock value after the movement, four decimals. */
  value: string;
  /** Quantity added (positive) or removed (negative) by this movement. */
  quantityChange: string;
  /** Value added or removed by this movement. */
  valueChange: string;
}

function textOf(value: unknown): string {
  return typeof value === "string" ? value : "";
}

function movementResult(out: Record<string, unknown>): MovementResult {
  const movement = (out.movement ?? {}) as Record<string, unknown>;
  const balance = (out.balance ?? {}) as Record<string, unknown>;
  return {
    quantity: textOf(balance.qty_physical),
    value: textOf(balance.value),
    quantityChange: textOf(movement.qty_delta),
    valueChange: textOf(movement.value_delta),
  };
}

export interface ReceiveStockInput {
  item_id: string;
  warehouse_id: string;
  /** `null` is the warehouse's default location. */
  location_id: string | null;
  qty: string;
  unit_cost: string;
  offset_account_number: string;
  accounting_date: string;
  book_id: string;
}

/** `inventory.receipt`: stock in with no purchase order (opening stock or a
 * manual receipt), debiting inventory and crediting the chosen account. */
export async function receiveStock(
  input: ReceiveStockInput,
  attemptKey: string,
): Promise<MovementResult> {
  const out = await runMovement(
    "inventory.receipt",
    { ...input, uom: null, source_document_id: null, source_line_id: null, is_return: false },
    attemptKey,
    input.book_id,
  );
  return movementResult(out);
}

export interface AdjustStockInput {
  item_id: string;
  warehouse_id: string;
  location_id: string | null;
  /** `QTY` moves quantity at the current unit cost; `VALUE` moves value only. */
  kind: "QTY" | "VALUE";
  /** Signed quantity change, for `QTY`. */
  qty_delta: string | null;
  /** Signed value change with four decimals, for `VALUE`. */
  value_delta: string | null;
  offset_account_number: string;
  accounting_date: string;
  book_id: string;
  reason: string;
  /** A count carries the balance version it was computed from; the server
   * refuses it if the balance has changed since. */
  expected_balance_version: number | null;
}

/** `inventory.adjust`: a count, a write-off or a revaluation. */
export async function adjustStock(
  input: AdjustStockInput,
  attemptKey: string,
): Promise<MovementResult> {
  const out = await runMovement(
    "inventory.adjust",
    { ...input, source_document_id: null, source_movement_id: null },
    attemptKey,
    input.book_id,
  );
  return movementResult(out);
}

export interface DispatchTransferInput {
  item_id: string;
  from_warehouse_id: string;
  from_location_id: string | null;
  to_warehouse_id: string;
  to_location_id: string | null;
  qty: string;
  dispatch_date: string;
  book_id: string;
}

/** `inventory.transfer.dispatch`: stock leaves the origin and waits in transit
 * until it is received at the destination or cancelled back. */
export async function dispatchTransfer(
  input: DispatchTransferInput,
  attemptKey: string,
): Promise<{ transfer_id: string }> {
  const out = await runMovement(
    "inventory.transfer.dispatch",
    { ...input, uom: null, source_document_id: null },
    attemptKey,
    input.book_id,
  );
  const transfer = (out.transfer ?? {}) as Record<string, unknown>;
  return { transfer_id: textOf(transfer.transfer_id) };
}

/** `inventory.transfer.receive`: all that is still in transit when `qty` is
 * `null`, otherwise that part of it. */
export async function receiveTransfer(
  input: { transfer_id: string; qty: string | null; receive_date: string },
  attemptKey: string,
  bookId?: string | null,
): Promise<void> {
  await runMovement("inventory.transfer.receive", { ...input }, attemptKey, bookId);
}

/** `inventory.transfer.cancel`: whatever is still in transit goes back to the
 * origin; anything already received stays received. */
export async function cancelTransfer(
  input: { transfer_id: string; cancel_date: string },
  attemptKey: string,
  bookId?: string | null,
): Promise<void> {
  await runMovement("inventory.transfer.cancel", { ...input }, attemptKey, bookId);
}
