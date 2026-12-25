//! Reads, commands and words for Items: the item list and editor, warehouses and
//! turnaround. Ported from the web's `features/{items,inventory}` so the two
//! say the same things. Money and quantities are the server's exact text; none
//! is ever converted to a number.
//!
//! `read`, `run` and the attempt keys here are also used by Contacts.

import { useRef } from "react";
import {
  ApiError,
  financeV2Api,
  requestJson,
  unwrapV2Read,
  type CallOptions,
  type JsonRecord,
  type JsonValue,
} from "@finops/api-client";

import { attemptKey } from "./attempt-key";
import { workspaceKeys } from "./query";
import { useDeniedOperations } from "./settings";
import { CommandRefused } from "./standard";

// ---------------------------------------------------------------------------
// plumbing
// ---------------------------------------------------------------------------

type Params = Record<string, string | number | boolean | null | undefined>;

export interface Page<T> {
  items: T[];
  next_cursor: string | null;
}

const withBook = (
  bookId: string | null | undefined,
  options: CallOptions,
): CallOptions =>
  bookId
    ? { ...options, headers: { "x-book-id": bookId, ...options.headers } }
    : options;

export async function read<T>(
  name: string,
  params: Params = {},
  options: CallOptions = {},
  bookId?: string | null,
): Promise<T> {
  const qs = new URLSearchParams();
  for (const [key, value] of Object.entries(params)) {
    if (value !== undefined && value !== null && value !== "")
      qs.set(key, String(value));
  }
  const suffix = qs.toString() ? `?${qs.toString()}` : "";
  return unwrapV2Read<T>(
    await requestJson<JsonValue>(
      `/api/v2/finance/reads/${name}${suffix}`,
      {},
      withBook(bookId, options),
    ),
  );
}

export async function readPage<T>(
  name: string,
  params: Params = {},
  options: CallOptions = {},
): Promise<Page<T>> {
  const page = await read<Partial<Page<T>>>(name, params, options);
  // An answer without items is not an empty list: say it could not be read.
  if (!page || !Array.isArray(page.items))
    throw new Error("The server did not send a list.");
  return { items: page.items, next_cursor: page.next_cursor ?? null };
}

/** Runs a command and returns its receipt's result. Anything but SUCCEEDED
 * throws the server's reason. */
export async function run(
  operation: string,
  payload: JsonRecord,
  key: string,
  bookId?: string | null,
): Promise<Record<string, unknown>> {
  const answer = await financeV2Api.commandWithRecovery(
    operation,
    payload,
    key,
    withBook(bookId, {}),
  );
  const receipt = answer.receipt;
  if (receipt?.state !== "SUCCEEDED") {
    throw new CommandRefused(
      receipt?.error_reason ??
        receipt?.error_code ??
        "It did not go through. Nothing was recorded.",
    );
  }
  return (receipt.result ?? {}) as Record<string, unknown>;
}

/** A lost answer is not a refusal: the same key must go again. */
export function outcomeUnknown(error: unknown): boolean {
  if (error instanceof CommandRefused) return false;
  return !(
    error instanceof ApiError &&
    error.status >= 400 &&
    error.status < 500
  );
}

/** One idempotency key per attempt: kept while the outcome is unknown, replaced
 * once the server has answered. */
export function useAttempt(prefix: string) {
  const ref = useRef<string | null>(null);
  return {
    key: (): string => (ref.current ??= attemptKey(prefix)),
    /** Call with nothing on success, with the error on failure. */
    settle: (error?: unknown): void => {
      if (error === undefined || !outcomeUnknown(error)) ref.current = null;
    },
  };
}

/** Whether this person's role may run an operation. */
export function useCan(): (operation: string) => boolean {
  const denied = useDeniedOperations();
  return (operation) => !denied.data?.has(operation);
}

/** Everything Items and Contacts cache, per workspace. */
export const suiteKeys = (tenant: string) => {
  const root = [...workspaceKeys.tenant(tenant), "suite"] as const;
  return {
    root,
    catalog: (q: string) => [...root, "catalog", q] as const,
    activeItems: () => [...root, "active-items"] as const,
    catalogItem: (id: string) => [...root, "catalog-item", id] as const,
    stockItems: () => [...root, "stock-items"] as const,
    warehouses: () => [...root, "warehouses"] as const,
    locations: () => [...root, "locations"] as const,
    stockDefaults: (bookId: string | null) =>
      [...root, "stock-defaults", bookId] as const,
    preferences: () => workspaceKeys.preferences(tenant),
    turnaround: (report: string, scope: unknown) =>
      [...root, "turnaround", report, scope] as const,
    party: (id: string) => [...root, "party", id] as const,
    paymentTerms: () => [...root, "payment-terms"] as const,
    beneficiaries: (id: string) => [...root, "beneficiaries", id] as const,
    headers: (partyId: string) => [...root, "headers", partyId] as const,
  };
};

// ---------------------------------------------------------------------------
// refusals, in words
// ---------------------------------------------------------------------------

const UNKNOWN_SENTENCE =
  "The connection dropped, so we could not confirm whether this was recorded. Submit again to find out. It will be recorded once, not twice.";

const RULES: ReadonlyArray<readonly [RegExp, string]> = [
  [
    /warehouse_has_stock/,
    "This warehouse still holds stock. Move it to another warehouse or write it off, then deactivate the warehouse.",
  ],
  [
    /warehouse_has_transit/,
    "A transfer from or to this warehouse is still in transit. Receive it or cancel it first.",
  ],
  [
    /warehouse_code_inactive/,
    "A warehouse with this code was deactivated, and a deactivated warehouse keeps its code. Choose another code.",
  ],
  [
    /warehouse_inactive/,
    "This warehouse is inactive, so it cannot take new stock or locations.",
  ],
  [
    /inv_warehouses:(?![0-9a-f]{8}-)/i,
    "A warehouse with this code already exists under a different name. Choose another code.",
  ],
  [/invalid_hsn_sac/, "Use 4, 6 or 8 digits for the HSN or SAC code."],
  [/invalid_tax_category/, "Use a lowercase category such as goods or exempt."],
  [
    /stock_sku_mismatch/,
    "The stock item's code must be the same as this item's code.",
  ],
  [
    /stock_already_linked/,
    "That stock item is already linked to another item.",
  ],
  [/service_cannot_have_stock/, "A service cannot be tracked in stock."],
  [/version_conflict/, "Someone changed this record. Reload it and try again."],
  [
    /account_inactive|chart_of_accounts:|account_missing/,
    "One of the accounts is not available. Choose another.",
  ],
  [
    /inv_replenishment_rules:/,
    "This reorder rule changed or is gone. Reload and try again.",
  ],
  [/party_not_vendor/, "That party is not a vendor. Choose a vendor."],
  [/capability:/, "You do not have permission to do this."],
];

export function refusalSentence(error: unknown, fallback: string): string {
  const text = error instanceof Error ? error.message : "";
  for (const [pattern, sentence] of RULES) {
    if (pattern.test(text)) return sentence;
  }
  return outcomeUnknown(error) ? UNKNOWN_SENTENCE : text || fallback;
}

// ---------------------------------------------------------------------------
// the item master
// ---------------------------------------------------------------------------

export interface CatalogItem {
  catalog_item_id: string;
  sku: string;
  label: string;
  description: string;
  item_kind: "GOOD" | "SERVICE";
  uom_code: string | null;
  status: "ACTIVE" | "INACTIVE";
  row_version: number;
  hsn_sac: string | null;
  tax_category: string | null;
  inv_item_id: string | null;
  stock_name: string | null;
  prices: Array<{ currency: string; unit_price: string }>;
}

export const listCatalogItems = (
  params: { q?: string; status?: string; limit?: number; cursor?: string },
  options: CallOptions = {},
) => readPage<CatalogItem>("commercial/list_catalog_items", params, options);

/** Every active item for a line's picker, which searches on the phone. */
export async function listActiveItems(
  options: CallOptions = {},
): Promise<CatalogItem[]> {
  const items: CatalogItem[] = [];
  let cursor: string | undefined;
  for (let page = 0; page < 10; page++) {
    const next = await listCatalogItems(
      { status: "ACTIVE", limit: 200, cursor },
      options,
    );
    items.push(...next.items);
    if (!next.next_cursor) break;
    cursor = next.next_cursor;
  }
  return items;
}

/** There is no read of one item, so the list is walked (inactive ones too). */
export async function findCatalogItem(
  id: string,
  options: CallOptions = {},
): Promise<CatalogItem | null> {
  let cursor: string | undefined;
  for (let page = 0; page < 25; page++) {
    const found = await listCatalogItems(
      { status: "ANY", limit: 200, cursor },
      options,
    );
    const item = found.items.find((row) => row.catalog_item_id === id);
    if (item) return item;
    if (!found.next_cursor) break;
    cursor = found.next_cursor;
  }
  return null;
}

export interface CatalogItemInput {
  sku: string;
  label: string;
  description: string;
  item_kind: "GOOD" | "SERVICE";
  uom_code?: string;
  /** Empty string clears. */
  hsn_sac: string;
  tax_category: string;
  price?: { currency: string; unit_price: string };
}

export async function upsertCatalogItem(
  input: CatalogItemInput,
  key: string,
): Promise<{ catalog_item_id: string; row_version: number }> {
  const out = await run(
    "commercial.catalog.upsert",
    {
      sku: input.sku,
      label: input.label,
      description: input.description,
      item_kind: input.item_kind,
      uom: input.uom_code
        ? {
            code: input.uom_code,
            label: input.uom_code,
            dimension: "COUNT",
            base_ratio: null,
          }
        : null,
      price: input.price
        ? {
            price_list: "BASE",
            currency: input.price.currency,
            unit_price: input.price.unit_price,
            valid_from: new Date().toISOString().slice(0, 10),
            valid_to: null,
          }
        : null,
      hsn_sac: input.hsn_sac,
      tax_category: input.tax_category,
    },
    key,
  );
  return {
    catalog_item_id: String(out.catalog_item_id ?? ""),
    row_version: Number(out.row_version ?? 0),
  };
}

export interface StockLink {
  catalog_item_id: string;
  inv_item_id: string | null;
  expected_version: number;
}

export const linkStockItem = (link: StockLink, key: string) =>
  run("commercial.catalog.link_stock", { ...link }, key);

export function hsnSacError(value: string): string | null {
  const v = value.trim();
  if (!v) return null;
  return /^\d{4}(\d{2}(\d{2})?)?$/.test(v) ? null : "Use 4, 6 or 8 digits.";
}

const CATEGORIES = [
  "goods",
  "services",
  "capital-goods",
  "exempt",
  "nil-rated",
  "zero-rated",
  "non-gst",
];
const INDIA_SLABS = ["gst-0", "gst-5", "gst-18", "gst-40"];

export function taxCategorySuggestions(
  country: string | null | undefined,
): string[] {
  return country?.toUpperCase() === "IN"
    ? [...INDIA_SLABS, ...CATEGORIES]
    : CATEGORIES;
}

export function taxCategoryError(value: string): string | null {
  const v = value.trim();
  if (!v) return null;
  return /^[a-z][a-z0-9_-]{0,30}$/.test(v)
    ? null
    : "Use lowercase letters, digits, dashes and underscores, starting with a letter.";
}

export function skuError(value: string): string | null {
  const v = value.trim();
  if (!v) return "Enter a code for this item.";
  return v.length <= 63 ? null : "Use up to 63 characters.";
}

export function priceError(value: string): string | null {
  const v = value.trim();
  return v && !/^\d{1,20}(\.\d{1,8})?$/.test(v)
    ? "Enter an amount such as 1500 or 1500.50."
    : null;
}

export function itemDetail(item: CatalogItem): string {
  return [
    item.sku,
    item.hsn_sac
      ? `${item.item_kind === "SERVICE" ? "SAC" : "HSN"} ${item.hsn_sac}`
      : null,
    item.tax_category,
    item.inv_item_id ? "In stock" : null,
  ]
    .filter(Boolean)
    .join(" · ");
}

/** Trailing zeros dropped, digits untouched: for quantities and for editing a
 * price. */
export function trimZeros(text: string): string {
  return text.includes(".") ? text.replace(/0+$/, "").replace(/\.$/, "") : text;
}

// ---------------------------------------------------------------------------
// stock setup and warehouses
// ---------------------------------------------------------------------------

export interface StockItem {
  item_id: string;
  sku: string;
  name: string;
  base_uom: string;
}

export const listStockItems = async (options: CallOptions = {}) =>
  (await readPage<StockItem>("inventory/list_items", { limit: 200 }, options))
    .items;

export interface StockAccount {
  account_id: string;
  account_number: string;
  account_name: string;
}

export interface StockDefaults {
  accounts: {
    inventory: StockAccount | null;
    cogs: StockAccount | null;
    stock_adjustment: StockAccount | null;
    /** Goods received and not invoiced yet. */
    grni?: StockAccount | null;
  };
  costing_policy: { method: string; effective_from: string } | null;
}

export const getStockDefaults = (bookId: string, options: CallOptions = {}) =>
  read<StockDefaults>("inventory/stock_defaults", {}, options, bookId);

export const createStockItem = async (
  input: {
    sku: string;
    name: string;
    base_uom: string;
    inventory_account_id: string;
    cogs_account_id: string;
    adjustment_account_id: string;
  },
  key: string,
) => String((await run("inventory.item.create", { ...input }, key)).item_id);

/** The only method the server accepts today. */
export const COSTING_METHOD = {
  value: "WEIGHTED_AVERAGE",
  label: "Weighted average",
};

export const chooseCostingMethod = (bookId: string, key: string) =>
  run(
    "inventory.costing_policy.set",
    {
      book_id: bookId,
      method: COSTING_METHOD.value,
      effective_from: new Date().toISOString().slice(0, 10),
    },
    key,
    bookId,
  );

export interface Warehouse {
  warehouse_id: string;
  code: string;
  name: string;
  lifecycle: "ACTIVE" | "INACTIVE";
  location_count: number;
  on_hand_value: string;
}

export interface Location {
  location_id: string;
  warehouse_id: string;
  code: string;
  is_default: boolean;
}

export const listWarehouses = async (options: CallOptions = {}) =>
  (
    await readPage<Warehouse>(
      "inventory/list_warehouses",
      { lifecycle: "ANY", limit: 200 },
      options,
    )
  ).items;

export const listLocations = async (options: CallOptions = {}) =>
  (
    await readPage<Location>(
      "inventory/list_locations",
      { limit: 200 },
      options,
    )
  ).items;

export const createWarehouse = (
  input: { code: string; name: string },
  key: string,
) => run("inventory.warehouse.create", { ...input }, key);

export const createLocation = (
  input: { warehouse_id: string; code: string },
  key: string,
) => run("inventory.location.create", { ...input }, key);

export const deactivateWarehouse = (warehouseId: string, key: string) =>
  run("inventory.warehouse.deactivate", { warehouse_id: warehouseId }, key);

export function codeError(value: string): string | null {
  const v = value.trim();
  if (!v) return "Enter a code.";
  return v.length <= 32 ? null : "Use up to 32 characters.";
}

// ---------------------------------------------------------------------------
// turnaround
// ---------------------------------------------------------------------------

export interface ReorderLine {
  item_id: string;
  sku: string;
  item_name: string;
  warehouse_id: string;
  warehouse_name: string;
  uom: string;
  reorder_point: string;
  reorder_qty: string;
  lead_time_days: number;
  preferred_vendor_party_id: string | null;
  vendor_name: string | null;
  on_hand: string;
  reserved: string;
  on_order: string;
  open_demand: string;
  projected: string;
  suggested_qty: string | null;
  last_price: string | null;
  currency: string | null;
  /** The version of the rule, which a change must carry. */
  rule_version: number;
  /** Projected available is at or below the reorder point. */
  due: boolean;
}

export interface ReorderException {
  item_id: string;
  item_name: string;
  warehouse_id: string;
  warehouse_name: string;
  units: string[];
}

export interface TurnaroundFigures {
  from: string;
  to: string;
  cogs: string;
  average_value: string;
  turns: string | null;
  days_on_hand: string | null;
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
  warehouse_name: string;
  qty_on_hand: string;
  value_on_hand: string;
  buckets: AgeBucket[];
}

export interface StockAging {
  as_of: string;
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
  overall: CycleStats | null;
  groups: CycleGroup[];
}

export type Scope = { item_id?: string; warehouse_id?: string };
export type Range = Scope & { from: string; to: string };

export const getReorderSuggestions = async (
  scope: Scope,
  options: CallOptions = {},
) => {
  const out = await read<{
    items?: ReorderLine[];
    exceptions?: ReorderException[];
  }>("inventory/reorder_suggestions", { ...scope, due_only: true }, options);
  return { items: out.items ?? [], exceptions: out.exceptions ?? [] };
};

/** Every reorder rule of one item, due or not. */
export const getReorderRules = async (
  itemId: string,
  options: CallOptions = {},
) => {
  const out = await read<{
    items?: ReorderLine[];
    exceptions?: ReorderException[];
  }>(
    "inventory/reorder_suggestions",
    { item_id: itemId, due_only: false },
    options,
  );
  return { items: out.items ?? [], exceptions: out.exceptions ?? [] };
};

/** Sets or clears the rule of one item at one warehouse. */
export const setReplenishment = (
  input: { item_id: string; warehouse_id: string; expected_version: number } & (
    | { clear: true }
    | {
        reorder_point: string;
        reorder_qty: string;
        lead_time_days: number;
        preferred_vendor_party_id: string | null;
      }
  ),
  key: string,
) => run("inventory.replenishment.set", { ...input }, key);

export interface RuleValues {
  warehouseId: string;
  point: string;
  qty: string;
  lead: string;
}

export function validateRule(values: RuleValues) {
  const quantity = /^\d{1,20}(\.\d{1,8})?$/;
  const lead = values.lead.trim();
  return {
    warehouse: values.warehouseId ? null : "Choose a warehouse.",
    point: quantity.test(values.point.trim())
      ? null
      : "Enter a number, zero or more.",
    qty:
      quantity.test(values.qty.trim()) && /[1-9]/.test(values.qty)
        ? null
        : "Enter a quantity above zero.",
    lead:
      /^\d{1,3}$/.test(lead) && Number(lead) <= 365
        ? null
        : "Enter whole days from 0 to 365.",
  };
}

/** The rule in one sentence. */
export function ruleSentence(line: ReorderLine): string {
  const vendor = line.vendor_name ? ` from ${line.vendor_name}` : "";
  return `Reorder at or below ${trimZeros(line.reorder_point)} ${line.uom}, ${trimZeros(line.reorder_qty)} ${line.uom} at a time${vendor}. Lead time ${daysText(String(line.lead_time_days))}.`;
}

export const getTurnaround = (range: Range, options: CallOptions = {}) =>
  read<TurnaroundFigures>("inventory/turnaround", range, options);

export const getStockAging = (scope: Scope, options: CallOptions = {}) =>
  read<StockAging>("inventory/stock_aging", { ...scope, limit: 100 }, options);

export const getOrderCycle = (range: Range, options: CallOptions = {}) =>
  read<CycleReport>("sales/order_cycle", range, options);

export const getPoCycle = (range: Range, options: CallOptions = {}) =>
  read<CycleReport>("procurement/po_cycle", range, options);

export type Period = "30" | "90" | "365";

export const PERIODS: ReadonlyArray<{ value: Period; label: string }> = [
  { value: "30", label: "Last 30 days" },
  { value: "90", label: "Last 90 days" },
  { value: "365", label: "Last 12 months" },
];

/** Ends today (a whole UTC day) and holds exactly that many days. */
export function periodRange(
  period: Period,
  today: Date,
): { from: string; to: string } {
  const end = Date.UTC(
    today.getUTCFullYear(),
    today.getUTCMonth(),
    today.getUTCDate(),
  );
  const iso = (ms: number) => new Date(ms).toISOString().slice(0, 10);
  return {
    from: iso(end - (Number(period) - 1) * 86_400_000),
    to: iso(end),
  };
}

export const NOT_ENOUGH_ACTIVITY = "Not enough activity";

export function daysText(value: string): string {
  const whole = value.replace(/\.0+$/, "");
  return `${whole} ${whole === "1" ? "day" : "days"}`;
}

export function leadTimeText(min: number | null, max: number | null): string {
  if (min === null || max === null) return "Not set";
  return min === max ? daysText(String(min)) : `${min} to ${max} days`;
}

export function cycleSentence(stats: CycleStats): string {
  const lines = `${stats.count} ${stats.count === 1 ? "line" : "lines"}`;
  return `${lines}, ${daysText(stats.average_days)} on average, ${daysText(
    stats.median_days,
  )} at the median, slowest ${daysText(String(stats.slowest_days))}`;
}

const BUCKET_NAMES = [
  "0 to 30 days",
  "31 to 60 days",
  "61 to 90 days",
  "91 to 180 days",
  "Over 180 days",
];

export const bucketName = (index: number): string =>
  BUCKET_NAMES[index] ?? "Older";

/** Above zero, judged from the text. */
const positive = (text: string): boolean =>
  !text.startsWith("-") && /[1-9]/.test(text);

export function projectionSentence(line: ReorderLine): string {
  const parts = [`${trimZeros(line.on_hand)} on hand`];
  if (positive(line.reserved))
    parts.push(`less ${trimZeros(line.reserved)} reserved`);
  if (positive(line.on_order))
    parts.push(`plus ${trimZeros(line.on_order)} on order`);
  if (positive(line.open_demand))
    parts.push(`less ${trimZeros(line.open_demand)} promised to customers`);
  return `${parts.join(", ")}.`;
}

export function exceptionSentence(exception: ReorderException): string {
  return `An open order for ${exception.item_name} is in ${exception.units.join(", ")}, and this item has no conversion for it. Add the conversion to the item so what is on order can be counted.`;
}

/** A draft order for one suggestion. Nothing is sent to the vendor. */
export async function draftReorder(
  input: {
    book_id: string;
    party_id: string;
    currency: string;
    catalog_item_id: string;
    description: string;
    uom: string;
    quantity: string;
    unit_price: string;
  },
  key: string,
): Promise<string> {
  const out = await run(
    "procurement.po.create",
    {
      book_id: input.book_id,
      party_id: input.party_id,
      budget_id: null,
      currency: input.currency,
      po_ref: null,
      lines: [
        {
          requisition_line_id: null,
          dimension_set_id: null,
          line_kind: "GOODS",
          description: input.description,
          catalog_item_id: input.catalog_item_id,
          uom_code: input.uom,
          ordered_qty: input.quantity,
          unit_price: input.unit_price,
          over_tolerance_pct: "0",
          // A stock item's account comes from the item.
          account_id: null,
        },
      ],
    },
    key,
    input.book_id,
  );
  return String((out.po as { po_id?: string } | undefined)?.po_id ?? "");
}
