//! Purchase orders on the phone: reads, commands and the rules of the order
//! screen, mirroring web (`features/purchases/{purchasesApi,orderModel,
//! receiveModel,errors}.ts`). Quantities and money are decimal text on the wire
//! and stay exact here: whole numbers of a power of ten (`BigInt`).

import type { CallOptions, JsonRecord } from "@finops/api-client";

import {
  isRefusal,
  readData,
  readItems,
  runPurchaseCommand,
} from "./purchases";
import { workspaceKeys } from "./query";
import { CHANGED_AFTER_RECORDING, changedAfterRecording } from "./attempt-key";

// ---------------------------------------------------------------------------
// exact decimals (the server's rounding: money to four places, halves to even)
// ---------------------------------------------------------------------------

export interface Dec {
  /** The value times 10^scale. */
  units: bigint;
  scale: number;
}

const QTY_SCALE = 8;
const MONEY_SCALE = 4;
export const ZERO: Dec = { units: 0n, scale: 0 };
const pow10 = (n: number): bigint => 10n ** BigInt(n);

export function parseDec(text: string): Dec | null {
  const match = /^(\d+)(?:\.(\d+))?$/.exec(text.trim());
  if (!match) return null;
  const whole = match[1] ?? "";
  const fraction = (match[2] ?? "").replace(/0+$/, "");
  if (fraction.length > QTY_SCALE || whole.length > 20) return null;
  return { units: BigInt(`${whole}${fraction}`), scale: fraction.length };
}

const decimal = (text: string): Dec => parseDec(text) ?? ZERO;

const rescale = (d: Dec, scale: number): bigint =>
  d.units * pow10(scale - d.scale);

export function add(a: Dec, b: Dec): Dec {
  const scale = Math.max(a.scale, b.scale);
  return { units: rescale(a, scale) + rescale(b, scale), scale };
}

export const sub = (a: Dec, b: Dec): Dec =>
  add(a, { units: -b.units, scale: b.scale });

export const isPositive = (a: Dec): boolean => a.units > 0n;

export const isOver = (a: Dec, b: Dec): boolean => isPositive(sub(a, b));

function format(units: bigint, scale: number): string {
  const negative = units < 0n;
  const digits = (negative ? -units : units)
    .toString()
    .padStart(scale + 1, "0");
  const whole = digits.slice(0, digits.length - scale);
  const text = scale
    ? `${whole}.${digits.slice(digits.length - scale)}`
    : whole;
  return negative ? `-${text}` : text;
}

/** Plain text, trailing zeros dropped: how the server renders a quantity. */
export function formatQty(a: Dec): string {
  let { units, scale } = a;
  while (scale > 0 && units % 10n === 0n) {
    units /= 10n;
    scale -= 1;
  }
  return format(units, scale);
}

/** Money text with exactly four places, halves to the even digit. */
export function decimalMoney(a: Dec): string {
  if (a.scale <= MONEY_SCALE)
    return format(rescale(a, MONEY_SCALE), MONEY_SCALE);
  const divisor = pow10(a.scale - MONEY_SCALE);
  let q = a.units / divisor;
  const twice = (a.units % divisor) * 2n;
  if (twice > divisor || (twice === divisor && q % 2n === 1n)) q += 1n;
  return format(q, MONEY_SCALE);
}

const lineValueOf = (quantity: Dec, unitPrice: string): Dec => {
  const price = decimal(unitPrice);
  return decimal(
    decimalMoney({
      units: quantity.units * price.units,
      scale: quantity.scale + price.scale,
    }),
  );
};

// ---------------------------------------------------------------------------
// rows and reads
// ---------------------------------------------------------------------------

export type PoLifecycle =
  | "DRAFT"
  | "SUBMITTED"
  | "APPROVED"
  | "REJECTED"
  | "PARTIALLY_RECEIVED"
  | "RECEIVED"
  | "CLOSED"
  | "CANCELLED";

export interface PurchaseOrderRow {
  po_id: string;
  po_ref: string | null;
  party_id: string;
  vendor_name: string | null;
  currency: string;
  committed_total: string;
  lifecycle: PoLifecycle;
  billing_state: "NONE" | "PARTIAL" | "FULL";
  book_id: string | null;
  line_count: number;
  lines_received: number;
  created_at: string;
}

export interface PoLineRow {
  po_line_id: string;
  line_kind: "GOODS" | "SERVICE";
  description: string;
  catalog_item_id: string | null;
  stock_linked: boolean;
  stock_item_id: string | null;
  uom_code: string | null;
  ordered_qty: string;
  unit_price: string;
  extended_amount: string;
  received_qty: string;
  returned_qty: string;
  net_received: string;
  outstanding: string;
  billed_qty: string;
  cancelled_qty: string;
  grni_qty: string;
  account_id: string | null;
  account_number: string | null;
  account_name: string | null;
}

export interface ReceiptRow {
  receipt_id: string;
  doc_kind: "RECEIPT" | "RETURN";
  receipt_ref: string;
  doc_date: string;
  lifecycle: "POSTED" | "PENDING_TOLERANCE" | "REJECTED";
  goods_line_count: number;
  total_value: string;
  currency: string;
  stocked: boolean;
}

export interface ReceiptLineRow {
  receipt_line_id: string;
  po_line_id: string;
  kind: "GOODS_RECEIPT" | "SERVICE_ACCEPTANCE" | "GOODS_RETURN";
  value_amount: string;
}

export interface PoEventRow {
  event_id: string;
  kind: string;
  created_at: string;
}

export interface BillMatchRow {
  match_id: string;
  bill_id: string;
  status: "PENDING_TOLERANCE" | "APPLIED" | "REJECTED";
  vendor_reference: string;
  currency: string;
  declared_total: string;
  line_count: number;
  breach_count: number;
  created_at: string;
}

export interface WarehouseRow {
  warehouse_id: string;
  code: string;
  name: string;
}

export interface LocationRow {
  location_id: string;
  code: string;
  lifecycle: string;
}

interface StockAccount {
  account_id: string;
  account_number: string;
  account_name: string;
}

export interface StockDefaults {
  accounts: {
    grni: StockAccount | null;
    stock_adjustment: StockAccount | null;
  };
  costing_policy: { method: string } | null;
}

export const orderKeys = {
  root: (tenant: string) =>
    [...workspaceKeys.tenant(tenant), "purchase-orders"] as const,
  list: (tenant: string, lifecycle: string, vendorId: string) =>
    [...orderKeys.root(tenant), "list", lifecycle, vendorId] as const,
  order: (tenant: string, poId: string) =>
    [...orderKeys.root(tenant), "order", poId] as const,
};

export const listPurchaseOrders = (
  filter: {
    lifecycle?: PoLifecycle | null;
    party_id?: string | null;
    po_id?: string;
    cursor?: string | null;
    limit?: number;
  } = {},
  options: CallOptions = {},
) =>
  readItems<PurchaseOrderRow>(
    "procurement/list_pos",
    { limit: 50, ...filter },
    options,
  );

export async function getPurchaseOrder(
  poId: string,
  options: CallOptions = {},
): Promise<PurchaseOrderRow | null> {
  const page = await listPurchaseOrders({ po_id: poId, limit: 1 }, options);
  return page.items[0] ?? null;
}

export const listPoLines = async (poId: string, options: CallOptions = {}) =>
  (
    await readItems<PoLineRow>(
      "procurement/list_po_lines",
      { po_id: poId, limit: 200 },
      options,
    )
  ).items;

export const listPoReceipts = async (poId: string, options: CallOptions = {}) =>
  (
    await readItems<ReceiptRow>(
      "procurement/list_receipts",
      { po_id: poId, limit: 200 },
      options,
    )
  ).items;

export const listPoEvents = async (poId: string, options: CallOptions = {}) =>
  (
    await readData<{ events?: PoEventRow[] }>(
      "procurement/get_po",
      { po_id: poId },
      options,
    )
  ).events ?? [];

export const listOrderMatches = async (
  poId: string,
  options: CallOptions = {},
) =>
  (
    await readItems<BillMatchRow>(
      "procurement/list_matches",
      { po_id: poId, limit: 50 },
      options,
    )
  ).items;

export const getReceiptLines = async (
  receiptId: string,
  options: CallOptions = {},
) =>
  (
    await readData<{ lines?: ReceiptLineRow[] }>(
      "procurement/get_receipt",
      { receipt_id: receiptId },
      options,
    )
  ).lines ?? [];

export const listWarehouses = async (options: CallOptions = {}) =>
  (
    await readItems<WarehouseRow>(
      "inventory/list_warehouses",
      { lifecycle: "ACTIVE", limit: 200 },
      options,
    )
  ).items;

export const listLocations = async (
  warehouseId: string,
  options: CallOptions = {},
) =>
  (
    await readItems<LocationRow>(
      "inventory/list_locations",
      { warehouse_id: warehouseId, limit: 200 },
      options,
    )
  ).items.filter((l) => l.lifecycle === "ACTIVE");

export const getStockDefaults = (bookId: string, options: CallOptions = {}) =>
  readData<StockDefaults>("inventory/stock_defaults", {}, options, bookId);

// ---------------------------------------------------------------------------
// status words and actions
// ---------------------------------------------------------------------------

export const LIFECYCLE: Record<
  PoLifecycle,
  { label: string; tone: "neutral" | "success" | "danger" }
> = {
  DRAFT: { label: "Draft", tone: "neutral" },
  SUBMITTED: { label: "Waiting for approval", tone: "neutral" },
  APPROVED: { label: "Approved", tone: "success" },
  REJECTED: { label: "Rejected", tone: "danger" },
  PARTIALLY_RECEIVED: { label: "Part received", tone: "neutral" },
  RECEIVED: { label: "Received", tone: "success" },
  CLOSED: { label: "Closed", tone: "success" },
  CANCELLED: { label: "Cancelled", tone: "neutral" },
};

export const BILLING = {
  NONE: "Not billed",
  PARTIAL: "Part billed",
  FULL: "Billed",
} as const;

export function receiptProgress(
  order: Pick<PurchaseOrderRow, "line_count" | "lines_received">,
): string {
  const { line_count: total, lines_received: received } = order;
  if (received <= 0) return "Nothing received yet";
  if (received >= total)
    return total === 1 ? "Received" : `All ${total} lines received`;
  return `${received} of ${total} ${total === 1 ? "line" : "lines"} received`;
}

export function orderActions(lifecycle: PoLifecycle) {
  return {
    submit:
      lifecycle === "DRAFT"
        ? "Submit for approval"
        : lifecycle === "REJECTED"
          ? "Submit again"
          : null,
    decide: lifecycle === "SUBMITTED",
    cancel: ["DRAFT", "SUBMITTED", "APPROVED", "PARTIALLY_RECEIVED"].includes(
      lifecycle,
    ),
    receive: lifecycle === "APPROVED" || lifecycle === "PARTIALLY_RECEIVED",
    returnGoods: lifecycle === "PARTIALLY_RECEIVED" || lifecycle === "RECEIVED",
    /** Goods have arrived, so a bill can be raised from the order. */
    bill: ["PARTIALLY_RECEIVED", "RECEIVED", "CLOSED"].includes(lifecycle),
  };
}

export const cancelConsequence = (lifecycle: PoLifecycle): string =>
  lifecycle === "PARTIALLY_RECEIVED"
    ? "Quantity not yet received is cancelled for good."
    : "The whole order is cancelled and cannot be reopened.";

export function orderName(
  order: Pick<PurchaseOrderRow, "po_ref" | "vendor_name">,
): string {
  if (order.po_ref) return `order ${order.po_ref}`;
  return order.vendor_name ? `order to ${order.vendor_name}` : "this order";
}

const EVENTS: Record<string, string> = {
  CREATED: "Created",
  SUBMITTED: "Submitted for approval",
  APPROVED: "Approved",
  REJECTED: "Rejected",
  RECEIPT_POSTED: "Goods received",
  RETURN_POSTED: "Goods returned to the vendor",
  RECEIVED: "Everything received",
  CLOSED: "Closed",
  CANCELLED: "Cancelled",
  BILLED: "Billed",
  PAID: "Paid",
  TOLERANCE_FLAGGED: "Over-receipt waiting for a decision",
  TOLERANCE_RESOLVED: "Over-receipt decided",
  BUDGET_DENIED: "Held back by the budget",
  COMMIT_RETRIED: "Budget check run again",
};

export const eventLabel = (kind: string): string => EVENTS[kind] ?? "Updated";

const MATCH_WORDS = {
  APPLIED: "Matched",
  PENDING_TOLERANCE: "Waiting for a decision",
  REJECTED: "Match rejected",
};

export const matchWords = (status: BillMatchRow["status"]): string =>
  MATCH_WORDS[status] ?? status;

export const receiptKindLabel = (
  receipt: Pick<ReceiptRow, "doc_kind" | "goods_line_count">,
): string => {
  if (receipt.doc_kind === "RETURN") return "Goods returned";
  return receipt.goods_line_count === 0 ? "Service accepted" : "Goods received";
};

export function receiptStateWords(receipt: ReceiptRow): string {
  if (receipt.lifecycle === "PENDING_TOLERANCE") return "Waiting for approval";
  if (receipt.lifecycle === "REJECTED") return "Rejected";
  if (receipt.doc_kind === "RETURN") return "Returned";
  if (!receipt.stocked) return "Not in stock yet";
  return receipt.goods_line_count === 0 ? "Recorded" : "In stock";
}

export const isPutIntoStockCandidate = (
  receipt: Pick<ReceiptRow, "doc_kind" | "lifecycle" | "stocked">,
): boolean =>
  receipt.doc_kind === "RECEIPT" &&
  receipt.lifecycle === "POSTED" &&
  !receipt.stocked;

// ---------------------------------------------------------------------------
// receiving, returning and billing: which lines and how much
// ---------------------------------------------------------------------------

export const isStockLine = (
  line: Pick<PoLineRow, "line_kind" | "stock_linked">,
): boolean => line.line_kind === "GOODS" && line.stock_linked;

/** What can go back: goods held and not billed. */
export function returnable(line: PoLineRow): Dec {
  if (line.line_kind !== "GOODS") return ZERO;
  const left = sub(decimal(line.net_received), decimal(line.billed_qty));
  return isPositive(left) ? left : ZERO;
}

export const receivableLines = (lines: PoLineRow[]): PoLineRow[] =>
  lines.filter((line) => isPositive(decimal(line.outstanding)));

export const returnableLines = (lines: PoLineRow[]): PoLineRow[] =>
  lines.filter((line) => isPositive(returnable(line)));

const billableQty = (line: PoLineRow): Dec =>
  sub(decimal(line.net_received), decimal(line.billed_qty));

export const billableLines = (lines: PoLineRow[]): PoLineRow[] =>
  lines.filter((line) => isPositive(billableQty(line)));

/** The lines of a bill raised from an order. A line whose goods were booked to
 * goods received not invoiced bills to that account; otherwise the person
 * chooses. */
export function orderBillLines(lines: PoLineRow[]) {
  return billableLines(lines).map((line) => {
    const held = decimal(line.net_received);
    return {
      description: line.description,
      quantity: formatQty(billableQty(line)),
      unitPrice: line.unit_price,
      itemId: line.catalog_item_id ?? "",
      uomCode: line.uom_code,
      sourceLineRef: `po-line:${line.po_line_id}`,
      toGrni: isPositive(held) && !isOver(held, decimal(line.grni_qty)),
    };
  });
}

/** The sentence a quantity box shows; `null` when it is fine or blank. */
export function entryError(text: string, ceiling?: Dec): string | null {
  if (!text.trim()) return null;
  const quantity = parseDec(text);
  if (!quantity || !isPositive(quantity))
    return "Enter a number above zero, up to 8 decimals.";
  if (ceiling && isOver(quantity, ceiling))
    return `Only ${formatQty(ceiling)} can be returned.`;
  return null;
}

export interface DocumentPlan {
  lines: { po_line_id: string; quantity: string }[];
  stockLines: number;
  otherLines: number;
  stockValue: Dec;
  otherValue: Dec;
  /** A booked line with no account: the server would refuse it. */
  withoutAccount: PoLineRow | null;
  /** A quantity over what is still on order. */
  overOrder: boolean;
}

/** The lines with a quantity entered, and what they are worth. */
export function documentPlan(
  lines: PoLineRow[],
  entries: Readonly<Record<string, string>>,
): DocumentPlan {
  const plan: DocumentPlan = {
    lines: [],
    stockLines: 0,
    otherLines: 0,
    stockValue: ZERO,
    otherValue: ZERO,
    withoutAccount: null,
    overOrder: false,
  };
  for (const line of lines) {
    const quantity = parseDec(entries[line.po_line_id] ?? "");
    if (!quantity || !isPositive(quantity)) continue;
    plan.lines.push({
      po_line_id: line.po_line_id,
      quantity: formatQty(quantity),
    });
    const value = lineValueOf(quantity, line.unit_price);
    if (isStockLine(line)) {
      plan.stockLines += 1;
      plan.stockValue = add(plan.stockValue, value);
    } else {
      plan.otherLines += 1;
      plan.otherValue = add(plan.otherValue, value);
      if (line.account_id == null) plan.withoutAccount ??= line;
    }
    if (isOver(quantity, decimal(line.outstanding))) plan.overOrder = true;
  }
  return plan;
}

/** How an approved receipt goes into stock: stock lines into the warehouse,
 * every other line booked to its order line's account. */
export function putPlan(
  receiptLines: ReceiptLineRow[],
  orderLines: PoLineRow[],
) {
  const byId = new Map(orderLines.map((line) => [line.po_line_id, line]));
  const lines: {
    receipt_line_id: string;
    item_id: string;
    uom: string | null;
  }[] = [];
  const accrueOnly: string[] = [];
  let stockValue = ZERO;
  let otherValue = ZERO;
  let withoutAccount: PoLineRow | null = null;
  let missing = false;
  for (const receiptLine of receiptLines) {
    const orderLine = byId.get(receiptLine.po_line_id);
    if (!orderLine) {
      missing = true;
      continue;
    }
    const value = decimal(receiptLine.value_amount);
    if (
      receiptLine.kind === "GOODS_RECEIPT" &&
      isStockLine(orderLine) &&
      orderLine.stock_item_id != null
    ) {
      lines.push({
        receipt_line_id: receiptLine.receipt_line_id,
        item_id: orderLine.stock_item_id,
        uom: orderLine.uom_code,
      });
      stockValue = add(stockValue, value);
    } else {
      accrueOnly.push(receiptLine.receipt_line_id);
      otherValue = add(otherValue, value);
      if (orderLine.account_id == null) withoutAccount ??= orderLine;
    }
  }
  return {
    lines,
    accrueOnly,
    stockValue,
    otherValue,
    withoutAccount,
    missing,
  };
}

// ---------------------------------------------------------------------------
// commands
// ---------------------------------------------------------------------------

export const submitPurchaseOrder = (poId: string, key: string) =>
  runPurchaseCommand("procurement.po.submit", { po_id: poId }, key);

export const decidePurchaseOrder = (
  poId: string,
  decision: "APPROVE" | "REJECT",
  reason: string | null,
  key: string,
) =>
  runPurchaseCommand(
    "procurement.po.decide",
    { po_id: poId, decision, reason },
    key,
  );

export const cancelPurchaseOrder = (poId: string, key: string) =>
  runPurchaseCommand(
    "procurement.po.cancel",
    { po_id: poId, lines: [], reason: null },
    key,
  );

export interface ReceiveInput {
  po_id: string;
  doc_kind: "RECEIPT" | "RETURN";
  receipt_ref: string;
  doc_date: string;
  lines: { po_line_id: string; quantity: string }[];
  warehouse_id: string | null;
  location_id: string | null;
  book_id: string;
  grni_account_number: string;
  stock_adjustment_account_number: string | null;
}

/** `procurement.receipt.receive`: records the document, moves its stock and
 * posts the books together. */
export async function receiveGoods(input: ReceiveInput, key: string) {
  const out = await runPurchaseCommand(
    "procurement.receipt.receive",
    { ...input, evidence_id: null } as unknown as JsonRecord,
    key,
    input.book_id,
  );
  const receipt = (out.receipt ?? {}) as { lifecycle?: string };
  return {
    lifecycle: receipt.lifecycle ?? "POSTED",
    deduplicated: out.deduplicated === true,
    conflict: out.conflict === true,
  };
}

/** `procurement.match.receive`: an approved receipt into stock, once. */
export const putIntoStock = (
  input: {
    receipt_id: string;
    warehouse_id: string | null;
    book_id: string;
    accounting_date: string;
    offset_account_number: string;
    lines: {
      receipt_line_id: string;
      item_id: string;
      location_id: string | null;
      uom: string | null;
    }[];
    accrue_only: string[];
  },
  key: string,
) => {
  const { accrue_only, lines, ...rest } = input;
  return runPurchaseCommand(
    "procurement.match.receive",
    {
      ...rest,
      ...(accrue_only.length ? { accrue_only } : {}),
      lines: lines.map((line) => ({ ...line, unit_cost: null })),
    },
    key,
    input.book_id,
  );
};

// ---------------------------------------------------------------------------
// a new order (web `features/purchases/orderModel`)
// ---------------------------------------------------------------------------

export interface OrderLineDraft {
  /** Local row identity; never sent. */
  rowId: number;
  itemId: string;
  /** The item is kept in stock, so its account comes from the item. */
  tracked: boolean;
  kind: "GOODS" | "SERVICE";
  description: string;
  uom: string;
  quantity: string;
  unitPrice: string;
  tolerance: string;
  accountId: string;
}

export interface OrderForm {
  vendorId: string;
  currency: string | null;
  reference: string;
  lines: OrderLineDraft[];
}

export const blankOrderLine = (rowId: number): OrderLineDraft => ({
  rowId,
  itemId: "",
  tracked: false,
  kind: "GOODS",
  description: "",
  uom: "",
  quantity: "1",
  unitPrice: "",
  tolerance: "",
  accountId: "",
});

export interface OrderLineErrors {
  description?: string;
  quantity?: string;
  unitPrice?: string;
  tolerance?: string;
  uom?: string;
  account?: string;
}

export interface OrderErrors {
  vendor?: string;
  currency?: string;
  reference?: string;
  lines: Array<OrderLineErrors | undefined>;
}

const priceOf = (text: string): Dec | null => {
  const value = parseDec(text);
  return value && value.scale <= MONEY_SCALE ? value : null;
};

function validateOrderLine(line: OrderLineDraft): OrderLineErrors | undefined {
  const errors: OrderLineErrors = {};
  const description = line.description.trim();
  if (!description) errors.description = "Describe what you are ordering.";
  else if (description.length > 512)
    errors.description = "Use up to 512 characters.";
  const quantity = parseDec(line.quantity);
  if (!quantity || !isPositive(quantity))
    errors.quantity = "Enter a quantity above zero, up to 8 decimals.";
  if (!priceOf(line.unitPrice))
    errors.unitPrice = "Enter a price with up to 4 decimals.";
  const tolerance = line.tolerance.trim() ? priceOf(line.tolerance) : ZERO;
  if (!tolerance || isOver(tolerance, { units: 100n, scale: 0 }))
    errors.tolerance = "Enter a percentage from 0 to 100.";
  if (line.uom.trim().length > 32) errors.uom = "Use up to 32 characters.";
  if (!line.tracked && !line.accountId)
    errors.account = "Choose the account this cost belongs to.";
  return Object.keys(errors).length ? errors : undefined;
}

export function validateOrder(form: OrderForm): OrderErrors {
  const errors: OrderErrors = { lines: form.lines.map(validateOrderLine) };
  if (!form.vendorId) errors.vendor = "Choose a vendor.";
  if (!form.currency) errors.currency = "Choose a currency.";
  if (form.reference.trim().length > 64)
    errors.reference = "Use up to 64 characters.";
  return errors;
}

export const hasOrderErrors = ({ lines, ...rest }: OrderErrors): boolean =>
  Object.values(rest).some(Boolean) || lines.some(Boolean);

/** `round4(quantity x unit price)`, the server's rule. */
export function orderLineAmount(line: OrderLineDraft): string | null {
  const quantity = parseDec(line.quantity);
  const price = priceOf(line.unitPrice);
  if (!quantity || !isPositive(quantity) || !price) return null;
  return decimalMoney({
    units: quantity.units * price.units,
    scale: quantity.scale + price.scale,
  });
}

export function orderTotal(lines: OrderLineDraft[]): string | null {
  let total = ZERO;
  for (const line of lines) {
    const amount = orderLineAmount(line);
    if (!amount) return null;
    total = add(total, decimal(amount));
  }
  return decimalMoney(total);
}

/** A draft order; it is submitted for approval from the order screen. */
export async function createPurchaseOrder(
  form: OrderForm,
  bookId: string,
  key: string,
): Promise<string> {
  const out = await runPurchaseCommand(
    "procurement.po.create",
    {
      book_id: bookId,
      party_id: form.vendorId,
      budget_id: null,
      currency: form.currency ?? "",
      po_ref: form.reference.trim() || null,
      lines: form.lines.map((line) => ({
        requisition_line_id: null,
        dimension_set_id: null,
        line_kind: line.tracked ? "GOODS" : line.kind,
        description: line.description.trim(),
        catalog_item_id: line.itemId || null,
        uom_code: line.uom.trim() || null,
        ordered_qty: line.quantity.trim(),
        unit_price: line.unitPrice.trim(),
        over_tolerance_pct: line.tolerance.trim() || "0",
        account_id: line.tracked ? null : line.accountId || null,
      })),
    },
    key,
    bookId,
  );
  return String((out.po as { po_id?: string } | undefined)?.po_id ?? "");
}

// ---------------------------------------------------------------------------
// refusals in words
// ---------------------------------------------------------------------------

const RULES: ReadonlyArray<readonly [RegExp, string]> = [
  [
    /self_approval/,
    "You submitted this order, so someone else has to approve it.",
  ],
  [/not_an_approver/, "You are not one of the approvers for this order."],
  [
    /approval_pending|approval_required/,
    "This order still needs another approval.",
  ],
  [
    /expired|approval_stale/,
    "The approval request expired. Submit the order again.",
  ],
  [
    /submit_requires_draft|decide_requires_submitted|cancel_not_permitted|po_not_receivable/,
    "The order has moved on. Refresh to see where it stands.",
  ],
  [
    /po_line_account_required|account_missing/,
    "A line has no account to book it to.",
  ],
  [/grni_role_unmapped/, "Choose a goods received not invoiced account."],
  [/stock_adjustment_role_unmapped/, "Choose a stock adjustment account."],
  [/warehouse_required/, "Choose the warehouse the stock goes into."],
  [/warehouse_inactive|location_inactive/, "That place is inactive."],
  [/costing_policy_missing/, "Choose how stock is valued before it moves."],
  [
    /return_exceeds/,
    "That is more than can be returned. Billed goods are corrected on the bill.",
  ],
  [
    /receipt_not_processed/,
    "Put the receipts into stock before returning goods.",
  ],
  [/insufficient_available/, "There is not enough stock to send back."],
  [
    /po_currency_not_functional/,
    "Goods can only be booked in the books' currency.",
  ],
  [
    /period:[0-9a-f-]+:state=|fiscal_period_missing|covering_period_missing/,
    "That date is not in an open accounting period.",
  ],
  [/lines_required/, "Add at least one line."],
  [/party_not_vendor/, "That party is not set up as a vendor."],
  [/over_tolerance_invalid/, "The tolerance must be from 0 up to 100."],
  [/decimal_scale_exceeded/, "Use fewer decimal places."],
  [
    /proc_purchase_orders:(?![0-9a-f]{8}-)/i,
    "An order with this reference already exists. Choose another reference.",
  ],
  [/capability:/, "You do not have permission to do this."],
];

/** The sentence for a refused order or receipt command. The server's machine
 * reason is never shown. */
export function orderRefusal(error: unknown, fallback: string): string {
  if (changedAfterRecording(error)) return CHANGED_AFTER_RECORDING;
  const text = error instanceof Error ? error.message : "";
  const rule = RULES.find(([pattern]) => pattern.test(text));
  if (rule) return rule[1];
  return isRefusal(error)
    ? fallback
    : "We could not confirm whether this was recorded. Try again: it will be recorded once.";
}
