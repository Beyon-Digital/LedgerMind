//! Pure rules for purchase orders (inventory spec S3): what each status means in
//! words, which actions an order offers, progress as a person reads it, and the
//! checks and exact totals of the order form. Nothing here touches the network
//! and nothing uses a binary float: quantities and money are `BigInt` decimals
//! that follow the server's rounding (money to four places, halves to even).

import type { PickerItem } from "@finops/ui/primitives";

import {
  MONEY_SCALE,
  QTY_SCALE,
  ZERO,
  add,
  compare,
  formatMoney,
  formatQty,
  inboundValue,
  parseDec,
  sign,
  type Dec,
} from "../inventory/decimal";
import type { ItemChoice } from "../suite/ItemPicker";
import type {
  BillingState,
  PoLifecycle,
  PoLineInput,
  PurchaseOrderInput,
  PurchaseOrderRow,
} from "./purchasesApi";

// ---------------------------------------------------------------------------
// status and progress
// ---------------------------------------------------------------------------

export type StatusIcon =
  | "draft"
  | "waiting"
  | "approved"
  | "rejected"
  | "partial"
  | "received"
  | "closed"
  | "cancelled";

export interface LifecycleView {
  label: string;
  /** Colour only for a clearly good or bad state; the icon and words carry it. */
  tone: "neutral" | "success" | "danger";
  icon: StatusIcon;
  /** One sentence for the order page: what the status means and what is next. */
  summary: string;
}

const LIFECYCLE: Record<PoLifecycle, LifecycleView> = {
  DRAFT: {
    label: "Draft",
    tone: "neutral",
    icon: "draft",
    summary: "This order has not been sent for approval yet.",
  },
  SUBMITTED: {
    label: "Waiting for approval",
    tone: "neutral",
    icon: "waiting",
    summary: "Someone with approval rights decides this order. They find it under Tasks.",
  },
  APPROVED: {
    label: "Approved",
    tone: "success",
    icon: "approved",
    summary: "This order is approved. Nothing has arrived yet.",
  },
  REJECTED: {
    label: "Rejected",
    tone: "danger",
    icon: "rejected",
    summary: "This order was rejected. Submit it again, or create a new order.",
  },
  PARTIALLY_RECEIVED: {
    label: "Part received",
    tone: "neutral",
    icon: "partial",
    summary: "Some of the goods have arrived.",
  },
  RECEIVED: {
    label: "Received",
    tone: "success",
    icon: "received",
    summary: "Everything on this order has arrived.",
  },
  CLOSED: {
    label: "Closed",
    tone: "success",
    icon: "closed",
    summary: "This order was received and billed in full.",
  },
  CANCELLED: {
    label: "Cancelled",
    tone: "neutral",
    icon: "cancelled",
    summary: "This order was cancelled.",
  },
};

export function lifecycleView(lifecycle: PoLifecycle): LifecycleView {
  return LIFECYCLE[lifecycle];
}

/** Every status in the order a purchase moves through, for the filter. */
export const LIFECYCLE_ORDER: readonly PoLifecycle[] = [
  "DRAFT",
  "SUBMITTED",
  "APPROVED",
  "REJECTED",
  "PARTIALLY_RECEIVED",
  "RECEIVED",
  "CLOSED",
  "CANCELLED",
];

const BILLING: Record<BillingState, string> = {
  NONE: "Not billed",
  PARTIAL: "Part billed",
  FULL: "Billed",
};

export function billingProgress(state: BillingState): string {
  return BILLING[state];
}

const plural = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

/** How much has arrived, counted in lines so orders that mix units still read
 * honestly. */
export function receiptProgress(order: Pick<PurchaseOrderRow, "line_count" | "lines_received">) {
  const { line_count: total, lines_received: received } = order;
  if (received <= 0) return "Nothing received yet";
  if (received >= total) return total === 1 ? "Received" : `All ${total} lines received`;
  return `${received} of ${plural(total, "line", "lines")} received`;
}

export interface OrderActions {
  /** The label of the submit action, or `null` when the order cannot be submitted. */
  submit: "Submit for approval" | "Submit again" | null;
  /** An approver can approve or reject. */
  decide: boolean;
  /** The order can be cancelled (what has not arrived yet). */
  cancel: boolean;
  /** Goods can be received against the order. */
  receive: boolean;
  /** Goods already held can be sent back to the vendor. */
  returnGoods: boolean;
}

export function orderActions(lifecycle: PoLifecycle): OrderActions {
  return {
    submit:
      lifecycle === "DRAFT"
        ? "Submit for approval"
        : lifecycle === "REJECTED"
          ? "Submit again"
          : null,
    decide: lifecycle === "SUBMITTED",
    cancel:
      lifecycle === "DRAFT" ||
      lifecycle === "SUBMITTED" ||
      lifecycle === "APPROVED" ||
      lifecycle === "PARTIALLY_RECEIVED",
    receive: lifecycle === "APPROVED" || lifecycle === "PARTIALLY_RECEIVED",
    returnGoods: lifecycle === "PARTIALLY_RECEIVED" || lifecycle === "RECEIVED",
  };
}

/** What cancelling does, in words, for the confirm dialog. */
export function cancelConsequence(lifecycle: PoLifecycle): string {
  if (lifecycle === "PARTIALLY_RECEIVED") {
    return "The quantity that has not arrived yet is cancelled. What has already been received stays received. This cannot be undone.";
  }
  return "The whole order is cancelled and cannot be reopened. Nothing has been received.";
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

export function eventLabel(kind: string): string {
  return EVENTS[kind] ?? "Updated";
}

/** The order's name for a heading or a dialog: its reference when it has one,
 * otherwise its vendor. Never an id. */
export function orderName(order: Pick<PurchaseOrderRow, "po_ref" | "vendor_name">): string {
  if (order.po_ref) return `order ${order.po_ref}`;
  return order.vendor_name ? `order to ${order.vendor_name}` : "this order";
}

/** A unit price as a person reads it: every digit the server holds, with at
 * least two decimal places (`12` reads `12.00`, `2.5` reads `2.50`). Nothing is
 * rounded. */
export function priceText(value: string): string {
  const parsed = parseDec(value, 12);
  if (!parsed) return value;
  const text = formatQty(parsed);
  const places = text.includes(".") ? (text.split(".")[1] ?? "").length : 0;
  if (places >= 2) return text;
  return `${text}${places === 0 ? "." : ""}${"0".repeat(2 - places)}`;
}

// ---------------------------------------------------------------------------
// the order form
// ---------------------------------------------------------------------------

export const PO_REF_MAX = 64;
export const DESCRIPTION_MAX = 512;
export const UOM_MAX = 32;
/** The highest over-receipt tolerance the form accepts, in percent. */
export const TOLERANCE_MAX = 100;

export interface LineValues {
  rowId: number;
  item: ItemChoice | null;
  kind: "GOODS" | "SERVICE";
  description: string;
  uom: string;
  quantity: string;
  unitPrice: string;
  tolerance: string;
  account: PickerItem | null;
}

export interface OrderValues {
  vendor: PickerItem | null;
  currency: string | null;
  reference: string;
  lines: LineValues[];
}

/** What a screen can hand the new-order form to start from: the vendor, the
 * currency, the values of the first line and one sentence saying where it came
 * from. The person reviews it and saves; nothing is created until they do. */
export interface PurchaseOrderPrefill {
  vendor: PickerItem | null;
  currency: string | null;
  line: Partial<Omit<LineValues, "rowId">>;
  note: string;
}

/** A line is tracked in stock when its item links a stock item. The stock
 * account then comes from the item, so no account is asked for. */
export function isStockTracked(line: Pick<LineValues, "item">): boolean {
  return line.item?.item.inv_item_id != null;
}

export function blankLine(rowId: number): LineValues {
  return {
    rowId,
    item: null,
    kind: "GOODS",
    description: "",
    uom: "",
    quantity: "1",
    unitPrice: "",
    tolerance: "",
    account: null,
  };
}

/** The line after an item is chosen (or cleared): its description and unit are
 * filled only where the person has not typed their own. */
export function withItem(line: LineValues, choice: ItemChoice | null): LineValues {
  if (!choice) return { ...line, item: null };
  const tracked = choice.item.inv_item_id != null;
  return {
    ...line,
    item: choice,
    kind: choice.item.item_kind === "SERVICE" ? "SERVICE" : "GOODS",
    description: line.description.trim() ? line.description : choice.item.label,
    uom: line.uom.trim() ? line.uom : (choice.item.uom_code ?? ""),
    account: tracked ? null : line.account,
  };
}

export interface LineErrors {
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
  noLines?: string;
  lines: Array<LineErrors | undefined>;
}

function quantityOf(text: string): { value: Dec | null; error?: string } {
  const raw = text.trim();
  if (!raw) return { value: null, error: "Enter a quantity." };
  const value = parseDec(raw, QTY_SCALE);
  if (!value) {
    return {
      value: null,
      error: /^\d+\.\d{9,}$/.test(raw)
        ? `Use at most ${QTY_SCALE} decimal places.`
        : "Enter a number such as 12 or 2.5.",
    };
  }
  if (sign(value) <= 0) return { value: null, error: "Enter a quantity above zero." };
  return { value };
}

function priceOf(text: string): { value: Dec | null; error?: string } {
  const raw = text.trim();
  if (!raw) return { value: null, error: "Enter a unit price." };
  const value = parseDec(raw, MONEY_SCALE);
  if (!value) {
    return {
      value: null,
      error: /^\d+\.\d{5,}$/.test(raw)
        ? `Use at most ${MONEY_SCALE} decimal places.`
        : "Enter a price such as 12 or 12.50.",
    };
  }
  return { value };
}

function toleranceOf(text: string): { value: Dec | null; error?: string } {
  const raw = text.trim();
  if (!raw) return { value: ZERO };
  const value = parseDec(raw, MONEY_SCALE);
  if (!value) return { value: null, error: "Enter a percentage such as 5 or 2.5." };
  if (compare(value, { units: BigInt(TOLERANCE_MAX), scale: 0 }) > 0) {
    return { value: null, error: `Use ${TOLERANCE_MAX} or less.` };
  }
  return { value };
}

export function validateLine(line: LineValues): LineErrors | undefined {
  const errors: LineErrors = {};
  if (!line.description.trim()) errors.description = "Describe what you are ordering.";
  else if (line.description.trim().length > DESCRIPTION_MAX) {
    errors.description = `Use up to ${DESCRIPTION_MAX} characters.`;
  }
  const quantity = quantityOf(line.quantity).error;
  if (quantity) errors.quantity = quantity;
  const price = priceOf(line.unitPrice).error;
  if (price) errors.unitPrice = price;
  const tolerance = toleranceOf(line.tolerance).error;
  if (tolerance) errors.tolerance = tolerance;
  if (line.uom.trim().length > UOM_MAX) errors.uom = `Use up to ${UOM_MAX} characters.`;
  if (!isStockTracked(line) && !line.account) {
    errors.account = "Choose the account this cost belongs to.";
  }
  return Object.keys(errors).length > 0 ? errors : undefined;
}

export function validateOrder(values: OrderValues): OrderErrors {
  const errors: OrderErrors = { lines: values.lines.map(validateLine) };
  if (!values.vendor) errors.vendor = "Choose a vendor.";
  if (!values.currency) errors.currency = "Choose a currency.";
  if (values.reference.trim().length > PO_REF_MAX) {
    errors.reference = `Use up to ${PO_REF_MAX} characters.`;
  }
  if (values.lines.length === 0) errors.noLines = "Add at least one line.";
  return errors;
}

export function hasErrors(errors: OrderErrors): boolean {
  return Boolean(
    errors.vendor ||
      errors.currency ||
      errors.reference ||
      errors.noLines ||
      errors.lines.some((line) => line !== undefined),
  );
}

/** What one line adds to the order: `round4(quantity × unit price)`, the server's
 * rule. `null` until both numbers are readable. */
export function lineAmount(line: Pick<LineValues, "quantity" | "unitPrice">): Dec | null {
  const quantity = quantityOf(line.quantity).value;
  const price = priceOf(line.unitPrice).value;
  return quantity && price ? inboundValue(quantity, price) : null;
}

/** The order's total as money text, or `null` while any line is unreadable. */
export function orderTotal(lines: ReadonlyArray<Pick<LineValues, "quantity" | "unitPrice">>) {
  let total = ZERO;
  for (const line of lines) {
    const amount = lineAmount(line);
    if (!amount) return null;
    total = add(total, amount);
  }
  return formatMoney(total);
}

/** The command payload for a valid form. Quantities and prices go as the person
 * typed them, trimmed: the server parses the exact text. */
export function toOrderInput(values: OrderValues, bookId: string): PurchaseOrderInput {
  const lines: PoLineInput[] = values.lines.map((line) => ({
    line_kind: isStockTracked(line) ? "GOODS" : line.kind,
    description: line.description.trim(),
    catalog_item_id: line.item?.id ?? null,
    uom_code: line.uom.trim() || null,
    ordered_qty: line.quantity.trim(),
    unit_price: line.unitPrice.trim(),
    over_tolerance_pct: line.tolerance.trim() || "0",
    account_id: isStockTracked(line) ? null : (line.account?.id ?? null),
  }));
  return {
    book_id: bookId,
    party_id: values.vendor?.id ?? "",
    currency: values.currency ?? "",
    po_ref: values.reference.trim() || null,
    lines,
  };
}
