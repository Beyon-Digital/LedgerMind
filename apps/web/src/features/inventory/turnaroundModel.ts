//! Pure rules for the turnaround screens (inventory spec S10): the date ranges,
//! the words for each figure (a figure that cannot be stated reads "Not enough
//! activity", never zero), the reorder rule form's checks, and the purchase
//! order a suggestion prefills. Nothing here touches the network and nothing
//! uses a binary float: quantities are exact decimals.

import type { PickerItem } from "@finops/ui/primitives";

import { itemChoice } from "../suite/ItemPicker";
import type { CatalogItem } from "../suite/api";
import type { PurchaseOrderPrefill } from "../purchases/orderModel";
import { QTY_SCALE, formatQty, parseDec, sign } from "./decimal";
import type {
  CycleStats,
  ReorderException,
  ReorderLine,
  ReplenishmentInput,
} from "./turnaroundApi";

// ---------------------------------------------------------------------------
// date ranges
// ---------------------------------------------------------------------------

export type Period = "30" | "90" | "365";

export const PERIODS: ReadonlyArray<{ value: Period; label: string; days: number }> = [
  { value: "30", label: "Last 30 days", days: 30 },
  { value: "90", label: "Last 90 days", days: 90 },
  { value: "365", label: "Last 12 months", days: 365 },
];

const DAY_MS = 86_400_000;

function isoDate(ms: number): string {
  return new Date(ms).toISOString().slice(0, 10);
}

/** The range that ends today (a whole UTC day) and starts `days - 1` days
 * earlier, so a 30 day range holds exactly 30 days. */
export function periodRange(period: Period, today: Date): { from: string; to: string } {
  const days = PERIODS.find((p) => p.value === period)?.days ?? 30;
  const end = Date.UTC(today.getUTCFullYear(), today.getUTCMonth(), today.getUTCDate());
  return { from: isoDate(end - (days - 1) * DAY_MS), to: isoDate(end) };
}

// ---------------------------------------------------------------------------
// the words for each figure
// ---------------------------------------------------------------------------

export const NOT_ENOUGH_ACTIVITY = "Not enough activity";

/** Stock turns: two decimals, or the reason there is none. */
export function turnsText(turns: string | null): string {
  return turns ?? NOT_ENOUGH_ACTIVITY;
}

/** Days on hand: one decimal, with the whole days read without ".0". */
export function daysOnHandText(days: string | null): string {
  return days === null ? NOT_ENOUGH_ACTIVITY : daysText(days);
}

/** A number of days as a person reads it: "8.8 days", "7 days", "1 day". */
export function daysText(value: string): string {
  const whole = value.replace(/\.0+$/, "");
  return `${whole} ${whole === "1" ? "day" : "days"}`;
}

/** What the declared lead times say: one value, a span, or that none is set. */
export function leadTimeText(min: number | null, max: number | null): string {
  if (min === null || max === null) return "Not set";
  return min === max ? daysText(String(min)) : `${min} to ${max} days`;
}

/** One line for a cycle: "4 lines, 8.8 days on average, 7 days at the median,
 * slowest 19 days". */
export function cycleSentence(stats: CycleStats): string {
  const lines = `${stats.count} ${stats.count === 1 ? "line" : "lines"}`;
  return `${lines}, ${daysText(stats.average_days)} on average, ${daysText(
    stats.median_days,
  )} at the median, slowest ${daysText(String(stats.slowest_days))}`;
}

/** The names of the five age buckets, in the order the server lists them. */
export const BUCKET_NAMES: readonly string[] = [
  "0 to 30 days",
  "31 to 60 days",
  "61 to 90 days",
  "91 to 180 days",
  "Over 180 days",
];

export function bucketName(index: number): string {
  return BUCKET_NAMES[index] ?? "Older";
}

// ---------------------------------------------------------------------------
// the reorder list
// ---------------------------------------------------------------------------

const qty = (text: string): string => {
  const parsed = parseDec(text, QTY_SCALE, true);
  return parsed ? formatQty(parsed) : text;
};

/** The suggestion as a person reads it: "Order 24 EA". */
export function suggestionText(line: ReorderLine): string {
  return line.suggested_qty ? `Order ${qty(line.suggested_qty)} ${line.uom}` : "Nothing to order";
}

/** How projected available is made up, in words. */
export function projectionSentence(line: ReorderLine): string {
  const parts = [`${qty(line.on_hand)} on hand`];
  if (sign(parseDec(line.reserved, QTY_SCALE) ?? { units: 0n, scale: 0 }) > 0) {
    parts.push(`less ${qty(line.reserved)} reserved`);
  }
  if (sign(parseDec(line.on_order, QTY_SCALE + QTY_SCALE) ?? { units: 0n, scale: 0 }) > 0) {
    parts.push(`plus ${qty(line.on_order)} on order`);
  }
  if (sign(parseDec(line.open_demand, QTY_SCALE + QTY_SCALE) ?? { units: 0n, scale: 0 }) > 0) {
    parts.push(`less ${qty(line.open_demand)} promised to customers`);
  }
  return `${parts.join(", ")}.`;
}

/** The rule in one sentence. */
export function ruleSentence(line: ReorderLine): string {
  const vendor = line.vendor_name ? ` from ${line.vendor_name}` : "";
  return `Reorder at or below ${qty(line.reorder_point)} ${line.uom}, ${qty(line.reorder_qty)} ${
    line.uom
  } at a time${vendor}. Lead time ${daysText(String(line.lead_time_days))}.`;
}

/** Why a rule could not be judged, with what to do about it. */
export function exceptionSentence(exception: ReorderException): string {
  const units = exception.units.join(", ");
  return `An open order for ${exception.item_name} is in ${units}, and this item has no conversion for it. Add the conversion to the item so what is on order can be counted.`;
}

// ---------------------------------------------------------------------------
// the reorder rule form
// ---------------------------------------------------------------------------

export const LEAD_TIME_MAX = 365;

export interface RuleValues {
  warehouseId: string;
  point: string;
  qty: string;
  lead: string;
  vendor: PickerItem | null;
}

export interface RuleErrors {
  warehouse?: string;
  point?: string;
  qty?: string;
  lead?: string;
}

export function blankRule(warehouseId = ""): RuleValues {
  return { warehouseId, point: "", qty: "", lead: "0", vendor: null };
}

export function valuesOf(line: ReorderLine): RuleValues {
  return {
    warehouseId: line.warehouse_id,
    point: qty(line.reorder_point),
    qty: qty(line.reorder_qty),
    lead: String(line.lead_time_days),
    vendor: line.preferred_vendor_party_id
      ? { id: line.preferred_vendor_party_id, label: line.vendor_name ?? "Vendor" }
      : null,
  };
}

function decimalError(text: string, label: string, positive: boolean): string | undefined {
  const raw = text.trim();
  if (!raw) return `Enter ${label}.`;
  const value = parseDec(raw, QTY_SCALE);
  if (!value) {
    return /^\d+\.\d{9,}$/.test(raw)
      ? `Use at most ${QTY_SCALE} decimal places.`
      : "Enter a number such as 10 or 2.5.";
  }
  if (positive && sign(value) <= 0) return `Enter ${label} above zero.`;
  return undefined;
}

export function validateRule(values: RuleValues, needWarehouse: boolean): RuleErrors {
  const errors: RuleErrors = {};
  if (needWarehouse && !values.warehouseId) errors.warehouse = "Choose a warehouse.";
  const point = decimalError(values.point, "a reorder point", false);
  if (point) errors.point = point;
  const quantity = decimalError(values.qty, "a reorder quantity", true);
  if (quantity) errors.qty = quantity;
  const lead = values.lead.trim();
  if (!/^\d{1,3}$/.test(lead) || Number(lead) > LEAD_TIME_MAX) {
    errors.lead = `Enter whole days from 0 to ${LEAD_TIME_MAX}.`;
  }
  return errors;
}

export function hasRuleErrors(errors: RuleErrors): boolean {
  return Object.values(errors).some(Boolean);
}

/** The command's payload from a valid form. Quantities go as plain decimal text. */
export function toRuleInput(
  values: RuleValues,
  itemId: string,
  expectedVersion: number,
): ReplenishmentInput {
  const point = parseDec(values.point.trim(), QTY_SCALE);
  const quantity = parseDec(values.qty.trim(), QTY_SCALE);
  return {
    item_id: itemId,
    warehouse_id: values.warehouseId,
    expected_version: expectedVersion,
    reorder_point: point ? formatQty(point) : values.point.trim(),
    reorder_qty: quantity ? formatQty(quantity) : values.qty.trim(),
    lead_time_days: Number(values.lead.trim()),
    preferred_vendor_party_id: values.vendor?.id ?? null,
  };
}

// ---------------------------------------------------------------------------
// draft purchase order from a suggestion
// ---------------------------------------------------------------------------

/** The purchase order a suggestion prefills: the preferred vendor, the item at
 * the suggested quantity in its base unit and the approved price when there is
 * one. The person reviews and saves it; nothing is sent to the vendor. */
export function reorderPrefill(line: ReorderLine, catalog: CatalogItem): PurchaseOrderPrefill {
  return {
    vendor: line.preferred_vendor_party_id
      ? { id: line.preferred_vendor_party_id, label: line.vendor_name ?? "Vendor" }
      : null,
    currency: line.currency,
    line: {
      item: itemChoice(catalog),
      kind: "GOODS",
      description: line.item_name,
      uom: line.uom,
      quantity: line.suggested_qty ? qty(line.suggested_qty) : "1",
      unitPrice: line.last_price ? qty(line.last_price) : "",
      account: null,
    },
    note: `For ${line.item_name} at ${line.warehouse_name}. ${projectionSentence(line)}`,
  };
}
