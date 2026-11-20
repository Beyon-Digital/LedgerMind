//! Typed calls for turnaround (inventory spec S10): the reorder suggestions, the
//! stock turn figures, stock aging, the order and purchase cycles, and the
//! command that sets or clears a reorder rule. Quantities and money are exact
//! decimal text end to end.

import { type CallOptions } from "@finops/api-client";

import { read, suiteKeys } from "../suite/api";
import { runMovement } from "./stockApi";

/** One reorder rule judged against stock, orders and demand
 * (`inventory/reorder_suggestions`). Every quantity is in the item's base unit
 * (`uom`). */
export interface ReorderLine {
  item_id: string;
  sku: string;
  item_name: string;
  warehouse_id: string;
  warehouse_code: string;
  warehouse_name: string;
  uom: string;
  reorder_point: string;
  reorder_qty: string;
  lead_time_days: number;
  /** The version of the rule, 0 when none (always at least 1 here). */
  rule_version: number;
  preferred_vendor_party_id: string | null;
  vendor_name: string | null;
  on_hand: string;
  reserved: string;
  on_order: string;
  /** Sales demand that holds no reservation. */
  open_demand: string;
  projected: string;
  /** True when projected available is at or below the reorder point. */
  due: boolean;
  suggested_qty: string | null;
  /** The approved price per base unit, with four decimals; `null` when none. */
  last_price: string | null;
  currency: string | null;
  price_po_ref: string | null;
}

/** A rule that could not be judged: an open order is in a unit with no
 * conversion to the base unit. */
export interface ReorderException {
  item_id: string;
  sku: string;
  item_name: string;
  warehouse_id: string;
  warehouse_code: string;
  warehouse_name: string;
  reason: "unit_not_convertible";
  units: string[];
}

export interface ReorderSuggestions {
  items: ReorderLine[];
  exceptions: ReorderException[];
}

export interface TurnaroundFigures {
  from: string;
  to: string;
  days: number;
  /** Money with four decimals. */
  cogs: string;
  opening_value: string;
  closing_value: string;
  average_value: string;
  /** Two decimals; `null` when there is not enough activity to state it. */
  turns: string | null;
  /** One decimal; `null` when there is not enough activity to state it. */
  days_on_hand: string | null;
  status: "ok" | "not_enough_activity";
}

export interface AgeBucket {
  label: string;
  qty: string;
  value: string;
}

export interface AgingRow {
  item_id: string;
  sku: string;
  item_name: string;
  uom: string;
  warehouse_id: string;
  warehouse_code: string;
  warehouse_name: string;
  qty_on_hand: string;
  value_on_hand: string;
  buckets: AgeBucket[];
}

export interface StockAging {
  as_of: string;
  /** The five buckets summed over every row. */
  buckets: AgeBucket[];
  row_count: number;
  truncated: boolean;
  rows: AgingRow[];
}

export interface CycleStats {
  count: number;
  average_days: string;
  median_days: string;
  slowest_days: number;
}

export interface CycleGroup extends CycleStats {
  item_id: string | null;
  sku: string | null;
  item_name: string | null;
  declared_lead_time_min_days: number | null;
  declared_lead_time_max_days: number | null;
}

export interface CycleReport {
  from: string;
  to: string;
  status: "ok" | "not_enough_activity";
  overall: CycleStats | null;
  groups: CycleGroup[];
}

// Type aliases, not interfaces: the read client takes a plain string record.
export type Scope = {
  item_id?: string;
  warehouse_id?: string;
};

export type Range = Scope & {
  from: string;
  to: string;
};

export const turnaroundKeys = {
  root: () => [...suiteKeys.root(), "turnaround"] as const,
  suggestions: (scope: Scope & { dueOnly: boolean }) =>
    [...turnaroundKeys.root(), "suggestions", scope] as const,
  figures: (range: Range) => [...turnaroundKeys.root(), "figures", range] as const,
  aging: (scope: Scope) => [...turnaroundKeys.root(), "aging", scope] as const,
  orderCycle: (range: Range) => [...turnaroundKeys.root(), "order-cycle", range] as const,
  poCycle: (range: Range) => [...turnaroundKeys.root(), "po-cycle", range] as const,
};

export function getReorderSuggestions(
  params: Scope & { due_only: boolean },
  options: CallOptions = {},
): Promise<ReorderSuggestions> {
  return read<Partial<ReorderSuggestions>>(
    "inventory",
    "reorder_suggestions",
    params,
    options,
  ).then((out) => ({ items: out.items ?? [], exceptions: out.exceptions ?? [] }));
}

export function getTurnaround(
  params: Range,
  options: CallOptions = {},
): Promise<TurnaroundFigures> {
  return read<TurnaroundFigures>("inventory", "turnaround", params, options);
}

export function getStockAging(
  params: Scope & { limit?: number },
  options: CallOptions = {},
): Promise<StockAging> {
  return read<StockAging>("inventory", "stock_aging", params, options);
}

export function getOrderCycle(params: Range, options: CallOptions = {}): Promise<CycleReport> {
  return read<CycleReport>("sales", "order_cycle", params, options);
}

export function getPoCycle(params: Range, options: CallOptions = {}): Promise<CycleReport> {
  return read<CycleReport>("procurement", "po_cycle", params, options);
}

/** What `inventory.replenishment.set` takes. `expected_version` is the version
 * the person read, 0 when they read no rule. */
export interface ReplenishmentInput {
  item_id: string;
  warehouse_id: string;
  expected_version: number;
  /** Remove the rule instead of setting it. */
  clear?: boolean;
  reorder_point?: string;
  reorder_qty?: string;
  lead_time_days?: number;
  preferred_vendor_party_id?: string | null;
}

/** Set or clear one reorder rule. Like a stock movement, an answer that never
 * came back leaves the outcome unknown, so the caller keeps its key and the
 * next submit is recorded once. */
export async function setReplenishment(
  input: ReplenishmentInput,
  attemptKey: string,
): Promise<{ cleared: boolean; row_version: number | null }> {
  const out = await runMovement("inventory.replenishment.set", { ...input }, attemptKey);
  const rule = out.rule as { row_version?: number } | null | undefined;
  return { cleared: out.cleared === true, row_version: rule?.row_version ?? null };
}
