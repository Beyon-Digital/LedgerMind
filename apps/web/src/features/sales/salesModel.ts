//! Pure rules for sales orders (inventory spec S9): what each status means in
//! words, which actions an order offers, progress as a person reads it, the
//! quantities a delivery or a return can take, and the checks and exact totals of
//! the order form. Nothing here touches the network and nothing uses a binary
//! float: quantities and money are `BigInt` decimals that follow the server's
//! rounding (money to four places, halves to even).

import type { PickerItem } from "@finops/ui/primitives";

import {
  MONEY_SCALE,
  QTY_SCALE,
  ZERO,
  add,
  compare,
  formatMoney,
  formatQty,
  fromInt,
  inboundValue,
  parseDec,
  ratio,
  sign,
  sub,
  type Dec,
} from "../inventory/decimal";
import { entryQuantity, isBlank, type Entries } from "../purchases/receiveModel";
import type { ItemChoice } from "../suite/ItemPicker";
import type {
  DeliveryLineRow,
  DeliveryResult,
  DeliveryRow,
  InvoiceStockLine,
  SalesLifecycle,
  SalesLineInput,
  SalesLineRow,
  SalesOrderInput,
  SalesOrderRow,
} from "./salesApi";

export type { Entries };

// ---------------------------------------------------------------------------
// status and progress
// ---------------------------------------------------------------------------

export type StatusIcon = "draft" | "confirmed" | "partial" | "delivered" | "closed" | "cancelled";

export interface LifecycleView {
  label: string;
  /** Colour only for a clearly good or bad state; the icon and words carry it. */
  tone: "neutral" | "success" | "danger";
  icon: StatusIcon;
  /** One sentence for the order page: what the status means and what is next. */
  summary: string;
}

const LIFECYCLE: Record<SalesLifecycle, LifecycleView> = {
  DRAFT: {
    label: "Draft",
    tone: "neutral",
    icon: "draft",
    summary: "This order is not confirmed yet. Confirm it to number it and start delivering.",
  },
  CONFIRMED: {
    label: "Confirmed",
    tone: "neutral",
    icon: "confirmed",
    summary: "This order is confirmed. Nothing has been delivered yet.",
  },
  PARTIALLY_DELIVERED: {
    label: "Part delivered",
    tone: "neutral",
    icon: "partial",
    summary: "Some of the goods have been delivered. Deliver the rest, or close the order short.",
  },
  DELIVERED: {
    label: "Delivered",
    tone: "success",
    icon: "delivered",
    summary: "Everything on this order has been delivered.",
  },
  CLOSED: {
    label: "Closed",
    tone: "neutral",
    icon: "closed",
    summary: "This order is closed. What was not delivered was cancelled.",
  },
  CANCELLED: {
    label: "Cancelled",
    tone: "neutral",
    icon: "cancelled",
    summary: "This order was cancelled.",
  },
};

export function lifecycleView(lifecycle: SalesLifecycle): LifecycleView {
  return LIFECYCLE[lifecycle];
}

/** Every status in the order a sale moves through, for the filter. */
export const LIFECYCLE_ORDER: readonly SalesLifecycle[] = [
  "DRAFT",
  "CONFIRMED",
  "PARTIALLY_DELIVERED",
  "DELIVERED",
  "CLOSED",
  "CANCELLED",
];

const plural = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

/** How much has been delivered, counted in lines so orders that mix units still
 * read honestly. */
export function deliveryProgress(
  order: Pick<SalesOrderRow, "lifecycle" | "line_count" | "lines_delivered">,
): string {
  if (order.lifecycle === "DRAFT") return "Not confirmed";
  if (order.lifecycle === "CANCELLED") return "Nothing delivered";
  const { line_count: total, lines_delivered: delivered } = order;
  if (delivered <= 0) return "Nothing delivered yet";
  if (delivered >= total) return total === 1 ? "Delivered" : `All ${total} lines delivered`;
  return `${delivered} of ${plural(total, "line", "lines")} delivered`;
}

/** The order's name for a heading or a dialog: its number, then its reference,
 * otherwise its customer. Never an id. */
export function orderName(
  order: Pick<SalesOrderRow, "order_number" | "order_ref" | "customer_name">,
): string {
  if (order.order_number) return `order ${order.order_number}`;
  if (order.order_ref) return `order ${order.order_ref}`;
  return order.customer_name ? `order for ${order.customer_name}` : "this order";
}

/** The order at the start of a sentence: "Order SO-000001", or "The order" when it
 * has neither a number nor a reference. */
export function orderLabel(order: Pick<SalesOrderRow, "order_number" | "order_ref">): string {
  const named = order.order_number ?? order.order_ref;
  return named ? `Order ${named}` : "The order";
}

const decimal = (text: string): Dec => parseDec(text, 12) ?? ZERO;

/** What can still be delivered of a line: the server's own figure. */
export function outstandingOf(line: Pick<SalesLineRow, "outstanding">): Dec {
  return decimal(line.outstanding);
}

/** What the customer holds of a line: delivered less returned. */
export function heldOf(line: Pick<SalesLineRow, "net_delivered">): Dec {
  return decimal(line.net_delivered);
}

/** The lines a person can deliver: anything with a quantity still outstanding. */
export function deliverableLines(lines: readonly SalesLineRow[]): SalesLineRow[] {
  return lines.filter((line) => sign(outstandingOf(line)) > 0);
}

/** Whether the customer holds nothing of the order. */
export function holdsNothing(lines: readonly SalesLineRow[]): boolean {
  return lines.every((line) => sign(heldOf(line)) <= 0);
}

/** Whether delivered goods are waiting to be invoiced. */
export function hasInvoiceable(lines: readonly SalesLineRow[]): boolean {
  return lines.some((line) => sign(decimal(line.invoiceable_qty)) > 0);
}

export interface OrderActions {
  /** Confirm a draft: it gets a number and may reserve stock. */
  confirm: boolean;
  /** Change a draft's terms and lines. */
  edit: boolean;
  /** Deliver goods against the order. */
  deliver: boolean;
  /** Draft an invoice for what was delivered and not invoiced. */
  invoice: boolean;
  /** Cancel a draft, or a confirmed order nothing was delivered on. */
  cancel: boolean;
  /** End a delivered or part-delivered order: what is outstanding is cancelled. */
  close: "Close short" | "Close order" | null;
}

/** The actions an order offers from its status and what its lines hold. */
export function orderActions(
  lifecycle: SalesLifecycle,
  lines: readonly SalesLineRow[],
): OrderActions {
  const live = lifecycle === "CONFIRMED" || lifecycle === "PARTIALLY_DELIVERED";
  return {
    confirm: lifecycle === "DRAFT",
    edit: lifecycle === "DRAFT",
    deliver: live && deliverableLines(lines).length > 0,
    invoice: (live || lifecycle === "DELIVERED" || lifecycle === "CLOSED") && hasInvoiceable(lines),
    cancel: lifecycle === "DRAFT" || (lifecycle === "CONFIRMED" && holdsNothing(lines)),
    close:
      lifecycle === "PARTIALLY_DELIVERED"
        ? "Close short"
        : lifecycle === "DELIVERED"
          ? "Close order"
          : null,
  };
}

/** Whether a delivery of the order can be corrected by a return: any live order,
 * or a closed one. */
export function canReturn(lifecycle: SalesLifecycle): boolean {
  return (
    lifecycle === "CONFIRMED" ||
    lifecycle === "PARTIALLY_DELIVERED" ||
    lifecycle === "DELIVERED" ||
    lifecycle === "CLOSED"
  );
}

/** What cancelling does, in words, for the confirm dialog. */
export function cancelConsequence(lifecycle: SalesLifecycle): string {
  return lifecycle === "DRAFT"
    ? "The draft is cancelled and cannot be reopened."
    : "The whole order is cancelled and cannot be reopened. Stock reserved for it is released. Nothing has been delivered.";
}

/** What closing does, in words, for the confirm dialog. */
export function closeConsequence(
  lifecycle: SalesLifecycle,
  lines: readonly SalesLineRow[],
): string {
  const open = deliverableLines(lines);
  if (lifecycle === "DELIVERED" || open.length === 0) {
    return "Nothing is left to deliver. The order is closed and cannot be reopened. Stock reserved for it is released.";
  }
  const left = open
    .map(
      (line) =>
        `${formatQty(outstandingOf(line))}${line.uom_code ? ` ${line.uom_code}` : ""} of ${line.description}`,
    )
    .join(", ");
  return `What has not been delivered (${left}) is cancelled and cannot be delivered later. Stock reserved for it is released. What was delivered stays delivered.`;
}

/** Names a delivery document: "Delivery SO-000001-D1", "Return SO-000001-R1". */
export function deliveryTitle(delivery: Pick<DeliveryRow, "doc_kind" | "delivery_ref">): string {
  return `${delivery.doc_kind === "RETURN" ? "Return" : "Delivery"} ${delivery.delivery_ref}`;
}

// ---------------------------------------------------------------------------
// quantities of a delivery or a return
// ---------------------------------------------------------------------------

/** The sentence a quantity box shows, or `null` when it is fine or blank. */
export function quantityError(
  text: string,
  ceiling: Dec,
  over: (ceiling: string) => string,
): string | null {
  if (isBlank(text)) return null;
  const quantity = entryQuantity(text);
  if (!quantity) return "Enter a number above zero, up to 8 decimals.";
  if (compare(quantity, ceiling) > 0) return over(formatQty(ceiling));
  return null;
}

/** One box on a delivery or return form: a line, the most it can take and what it
 * is called. */
export interface QuantityRow {
  id: string;
  label: string;
  unit: string | null;
  ceiling: Dec;
  /** The sentence under the box. */
  help: string;
  /** The sentence for a quantity above the ceiling. */
  over: (ceiling: string) => string;
}

/** The rows with a quantity entered, with that quantity. */
export function chosenRows(
  rows: readonly QuantityRow[],
  entries: Entries,
): Array<{ row: QuantityRow; quantity: Dec }> {
  return rows.flatMap((row) => {
    const quantity = entryQuantity(entries[row.id] ?? "");
    return quantity ? [{ row, quantity }] : [];
  });
}

export interface QuantityChecks {
  /** At least one line has a quantity. */
  lines: string | null;
  /** A quantity that is not a number, or is above what the line can take. */
  quantities: string | null;
}

export function quantityChecks(rows: readonly QuantityRow[], entries: Entries): QuantityChecks {
  const chosen = chosenRows(rows, entries);
  const bad = rows.some(
    (row) => quantityError(entries[row.id] ?? "", row.ceiling, row.over) !== null,
  );
  return {
    lines: chosen.length === 0 ? "Enter a quantity for at least one line." : null,
    quantities: bad ? "Fix the quantities marked above." : null,
  };
}

/** The unit text next to a quantity: `3 BOX`. */
export function withUnit(quantity: Dec, unit: string | null): string {
  return `${formatQty(quantity)}${unit ? ` ${unit}` : ""}`;
}

// ---- delivering an order ---------------------------------------------------

/** A line is delivered from stock when it was linked to a stock item at confirm. */
export function isStockLine(line: Pick<SalesLineRow, "inv_item_id">): boolean {
  return line.inv_item_id !== null;
}

/** The delivery form's rows: each deliverable line with what is outstanding. */
export function deliveryRows(lines: readonly SalesLineRow[]): QuantityRow[] {
  return deliverableLines(lines).map((line) => ({
    id: line.sales_line_id,
    label: line.description,
    unit: line.uom_code,
    ceiling: outstandingOf(line),
    help: `${withUnit(outstandingOf(line), line.uom_code)} still to deliver. Leave it empty to deliver none of it.`,
    over: (ceiling) => `Only ${ceiling} is left to deliver.`,
  }));
}

/** The lines of the order that hold a reservation and are being delivered now. */
export function reservedIn(lines: readonly SalesLineRow[], entries: Entries): SalesLineRow[] {
  return deliverableLines(lines).filter(
    (line) =>
      line.reservation_state === "ACTIVE" &&
      sign(decimal(line.reserved_qty)) > 0 &&
      entryQuantity(entries[line.sales_line_id] ?? "") !== null,
  );
}

/** How the person settled a reservation held at another place. */
export type Resolution = "reserved" | "release";

export interface DeliveryChecks {
  reference: string | null;
  warehouse: string | null;
  resolution: string | null;
  quantities: string | null;
  lines: string | null;
}

export const DELIVERY_REF_MAX = 127;

export function deliveryChecks(input: {
  reference: string;
  warehouse: string | null;
  needsWarehouse: boolean;
  rows: readonly QuantityRow[];
  entries: Entries;
  mismatch: boolean;
  resolution: Resolution | null;
}): DeliveryChecks {
  const q = quantityChecks(input.rows, input.entries);
  return {
    reference:
      input.reference.trim().length > DELIVERY_REF_MAX
        ? `Use up to ${DELIVERY_REF_MAX} characters.`
        : null,
    warehouse:
      input.needsWarehouse && !input.warehouse ? "Choose the warehouse to deliver from." : null,
    resolution:
      input.mismatch && input.resolution === null
        ? "Choose what happens to the reservation."
        : null,
    quantities: q.quantities,
    lines: q.lines,
  };
}

/** The command's lines: the quantities as typed (trimmed to plain decimal text),
 * the location only on a stock line. */
export function deliveryLines(
  chosen: ReadonlyArray<{ row: QuantityRow; quantity: Dec }>,
  lines: readonly SalesLineRow[],
  locationId: string | null,
): Array<{ sales_line_id: string; qty: string; location_id: string | null }> {
  return chosen.map(({ row, quantity }) => {
    const line = lines.find((l) => l.sales_line_id === row.id);
    return {
      sales_line_id: row.id,
      qty: formatQty(quantity),
      location_id: line && isStockLine(line) ? locationId : null,
    };
  });
}

/** What was recorded, in a sentence, from the server's own result. */
export function deliveredSentence(result: DeliveryResult, kind: "delivery" | "return"): string {
  if (result.deduplicated)
    return `${result.deliveryRef} was already recorded, so nothing was added.`;
  const noun = kind === "delivery" ? "Delivery" : "Return";
  const lines = plural(result.lines, "line", "lines");
  let cost = ZERO;
  for (const value of result.values) cost = add(cost, parseDec(value, MONEY_SCALE) ?? ZERO);
  const posted =
    result.values.length > 0
      ? kind === "delivery"
        ? ` Cost of goods sold of ${formatMoney(cost)} was posted.`
        : ` Cost of goods sold of ${formatMoney(cost)} was reversed.`
      : "";
  const freed =
    result.released > 0
      ? ` ${plural(result.released, "reservation was", "reservations were")} released.`
      : "";
  return `${noun} ${result.deliveryRef} recorded: ${lines}.${posted}${freed}`;
}

// ---- returning a delivery ---------------------------------------------------

/** What can still come back of a delivery line: delivered less already returned. */
export function returnableOf(line: Pick<DeliveryLineRow, "qty" | "returned_qty">): Dec {
  const left = sub(decimal(line.qty), decimal(line.returned_qty));
  return sign(left) > 0 ? left : ZERO;
}

export function returnableDeliveryLines(lines: readonly DeliveryLineRow[]): DeliveryLineRow[] {
  return lines.filter((line) => sign(returnableOf(line)) > 0);
}

/** The return form's rows: each delivery line with something left to bring back. */
export function returnRows(lines: readonly DeliveryLineRow[]): QuantityRow[] {
  return returnableDeliveryLines(lines).map((line) => ({
    id: line.delivery_line_id,
    label: line.description ?? line.item_name ?? "Line",
    unit: line.uom_code,
    ceiling: returnableOf(line),
    help: `${withUnit(returnableOf(line), line.uom_code)} can come back. Leave it empty to return none of it.`,
    over: (ceiling) => `Only ${ceiling} can come back.`,
  }));
}

// ---- delivering an invoice ----------------------------------------------------

/** What is still to deliver of an invoice line: the server's own figure. */
export function toDeliverOf(line: Pick<InvoiceStockLine, "to_deliver">): Dec {
  return decimal(line.to_deliver);
}

export function invoiceDeliverableLines(lines: readonly InvoiceStockLine[]): InvoiceStockLine[] {
  return lines.filter((line) => sign(toDeliverOf(line)) > 0);
}

export function invoiceRows(lines: readonly InvoiceStockLine[]): QuantityRow[] {
  return invoiceDeliverableLines(lines).map((line) => ({
    id: line.line_id,
    label: line.description,
    unit: line.uom_code,
    ceiling: toDeliverOf(line),
    help: `${withUnit(toDeliverOf(line), line.uom_code)} still to deliver. Leave it empty to deliver none of it.`,
    over: (ceiling) => `Only ${ceiling} is left to deliver.`,
  }));
}

/** The fulfilment state these deliveries lead to, derived from gross delivered
 * quantities exactly as the server does: fulfilled when every stock line has had
 * its whole invoiced quantity delivered, part delivered otherwise. */
export function stateAfter(
  lines: readonly InvoiceStockLine[],
  entries: Entries,
): "PARTIAL" | "FULFILLED" {
  const complete = lines.every((line) => {
    const delivered = decimal(line.delivered_qty);
    const now = entryQuantity(entries[line.line_id] ?? "") ?? ZERO;
    return compare(add(delivered, now), decimal(line.quantity)) >= 0;
  });
  return complete ? "FULFILLED" : "PARTIAL";
}

const FULFILMENT_WORDS = {
  NOT_STARTED: "Nothing delivered yet",
  PARTIAL: "Part delivered",
  FULFILLED: "Fully delivered",
  CANCELLED: "Cancelled",
} as const;

export function fulfilmentWords(state: keyof typeof FULFILMENT_WORDS): string {
  return FULFILMENT_WORDS[state];
}

// ---------------------------------------------------------------------------
// the order form
// ---------------------------------------------------------------------------

export const ORDER_REF_MAX = 127;
export const MEMO_MAX = 1024;
export const DESCRIPTION_MAX = 512;
export const UOM_MAX = 32;
/** The most decimal places a discount percentage can carry. */
export const PERCENT_SCALE = 6;

export interface LineValues {
  rowId: number;
  item: ItemChoice | null;
  /** The item is tracked in stock, so the line is delivered from a warehouse. */
  stock: boolean;
  description: string;
  uom: string;
  quantity: string;
  unitPrice: string;
  discount: string;
  /** The tax code the line already carries. The form has no field for it; it is
   * held so that editing a draft sends it back instead of erasing it. */
  taxCode: string | null;
}

export interface OrderValues {
  customer: PickerItem | null;
  orderDate: string;
  requestedDate: string;
  reference: string;
  warehouse: string | null;
  reserveStock: boolean;
  memo: string;
  lines: LineValues[];
}

export function blankLine(rowId: number): LineValues {
  return {
    rowId,
    item: null,
    stock: false,
    description: "",
    uom: "",
    quantity: "1",
    unitPrice: "",
    discount: "",
    taxCode: null,
  };
}

/** The line after an item is chosen (or cleared): its description, unit and price
 * are filled only where the person has not typed their own. */
export function withItem(
  line: LineValues,
  choice: ItemChoice | null,
  currency: string | null,
): LineValues {
  if (!choice) return { ...line, item: null, stock: false };
  const price = choice.item.prices.find((p) => p.currency === currency)?.unit_price ?? "";
  return {
    ...line,
    item: choice,
    stock: choice.item.inv_item_id !== null,
    description: line.description.trim() ? line.description : choice.item.label,
    uom: line.uom.trim() ? line.uom : (choice.item.uom_code ?? ""),
    unitPrice: line.unitPrice.trim() ? line.unitPrice : price,
  };
}

export interface LineErrors {
  description?: string;
  quantity?: string;
  unitPrice?: string;
  discount?: string;
  uom?: string;
}

export interface OrderErrors {
  customer?: string;
  orderDate?: string;
  requestedDate?: string;
  reference?: string;
  memo?: string;
  warehouse?: string;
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
  const value = parseDec(raw, 8);
  if (!value) {
    return {
      value: null,
      error: /^\d+\.\d{9,}$/.test(raw)
        ? "Use at most 8 decimal places."
        : "Enter a price such as 12 or 12.50.",
    };
  }
  return { value };
}

function discountOf(text: string): { value: Dec | null; error?: string } {
  const raw = text.trim();
  if (!raw) return { value: ZERO };
  const value = parseDec(raw, PERCENT_SCALE);
  if (!value) return { value: null, error: "Enter a percentage such as 5 or 2.5." };
  if (compare(value, fromInt(100)) > 0) return { value: null, error: "Use 100 or less." };
  return { value };
}

const DATE = /^\d{4}-\d{2}-\d{2}$/;
const validDate = (value: string) => DATE.test(value) && !Number.isNaN(Date.parse(value));

export function validateLine(line: LineValues): LineErrors | undefined {
  const errors: LineErrors = {};
  if (!line.description.trim()) errors.description = "Describe what you are selling.";
  else if (line.description.trim().length > DESCRIPTION_MAX) {
    errors.description = `Use up to ${DESCRIPTION_MAX} characters.`;
  }
  const quantity = quantityOf(line.quantity).error;
  if (quantity) errors.quantity = quantity;
  const price = priceOf(line.unitPrice).error;
  if (price) errors.unitPrice = price;
  const discount = discountOf(line.discount).error;
  if (discount) errors.discount = discount;
  if (line.uom.trim().length > UOM_MAX) errors.uom = `Use up to ${UOM_MAX} characters.`;
  return Object.keys(errors).length > 0 ? errors : undefined;
}

export function validateOrder(values: OrderValues): OrderErrors {
  const errors: OrderErrors = { lines: values.lines.map(validateLine) };
  if (!values.customer) errors.customer = "Choose a customer.";
  if (!validDate(values.orderDate)) errors.orderDate = "Enter a date.";
  if (values.requestedDate && !validDate(values.requestedDate)) {
    errors.requestedDate = "Enter a date, or leave it empty.";
  }
  if (values.reference.trim().length > ORDER_REF_MAX) {
    errors.reference = `Use up to ${ORDER_REF_MAX} characters.`;
  }
  if (values.memo.trim().length > MEMO_MAX) errors.memo = `Use up to ${MEMO_MAX} characters.`;
  if (values.reserveStock && !values.warehouse) {
    errors.warehouse = "Choose the warehouse the stock is reserved at.";
  }
  if (values.lines.length === 0) errors.noLines = "Add at least one line.";
  return errors;
}

export function hasErrors(errors: OrderErrors): boolean {
  return Boolean(
    errors.customer ||
      errors.orderDate ||
      errors.requestedDate ||
      errors.reference ||
      errors.memo ||
      errors.warehouse ||
      errors.noLines ||
      errors.lines.some((line) => line !== undefined),
  );
}

/** What one line adds to the order: `round4(quantity x price)` less
 * `round4(that x percent / 100)`, the server's rule (and the invoice's). `null`
 * until the numbers are readable. */
export function lineAmount(
  line: Pick<LineValues, "quantity" | "unitPrice" | "discount">,
): Dec | null {
  const quantity = quantityOf(line.quantity).value;
  const price = priceOf(line.unitPrice).value;
  const discount = discountOf(line.discount).value;
  if (!quantity || !price || !discount) return null;
  const extension = inboundValue(quantity, price);
  const taken = ratio(
    { units: extension.units * discount.units, scale: extension.scale + discount.scale },
    fromInt(100),
    MONEY_SCALE,
  );
  return sub(extension, taken);
}

/** The order's total as money text, or `null` while any line is unreadable. */
export function orderTotal(lines: ReadonlyArray<LineValues>): string | null {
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
export function toOrderInput(values: OrderValues, bookId: string): SalesOrderInput {
  const lines: SalesLineInput[] = values.lines.map((line) => ({
    catalog_item_id: line.item?.id ?? null,
    description: line.description.trim(),
    uom_code: line.uom.trim() || null,
    ordered_qty: line.quantity.trim(),
    unit_price: line.unitPrice.trim(),
    discount_percent: line.discount.trim() || "0",
    tax_code: line.taxCode,
  }));
  return {
    book_id: bookId,
    party_id: values.customer?.id ?? "",
    order_ref: values.reference.trim() || null,
    order_date: values.orderDate,
    requested_date: values.requestedDate || null,
    warehouse_id: values.warehouse,
    reserve_stock: values.reserveStock,
    memo: values.memo.trim() || null,
    lines,
  };
}

/** A line of an existing draft as the form holds it. The picker needs an item to
 * show, so one is made from the line's own item name and code. */
export function lineValuesOf(row: SalesLineRow, rowId: number): LineValues {
  const item: ItemChoice | null =
    row.catalog_item_id !== null
      ? {
          id: row.catalog_item_id,
          label: row.item_name ?? row.description,
          detail: row.item_sku ?? undefined,
          item: {
            catalog_item_id: row.catalog_item_id,
            sku: row.item_sku ?? "",
            label: row.item_name ?? row.description,
            description: "",
            item_kind: "GOOD",
            uom_code: row.uom_code,
            status: "ACTIVE",
            row_version: 0,
            hsn_sac: null,
            tax_category: null,
            inv_item_id: null,
            stock_name: null,
            prices: [],
          },
        }
      : null;
  return {
    rowId,
    item,
    stock: row.stock_linked,
    description: row.description,
    uom: row.uom_code ?? "",
    quantity: row.ordered_qty,
    unitPrice: row.unit_price,
    discount: row.discount_percent === "0" ? "" : row.discount_percent,
    taxCode: row.tax_code,
  };
}
