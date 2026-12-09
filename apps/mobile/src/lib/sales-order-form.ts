//! The sales order form and the quantities of a delivery or a return, with the
//! web's checks (`features/sales/salesModel`). Quantities and money stay exact
//! decimal text; the server's own total is what the order shows afterwards.

import type { JsonRecord } from "@finops/api-client";

import {
  add,
  decimalMoney,
  formatQty,
  isOver,
  isPositive,
  parseDec,
  sub,
  ZERO,
  type Dec,
} from "./purchase-orders";
import {
  hasQuantity,
  runSalesCommand,
  type DeliveryLine,
  type SalesLine,
  type SalesOrderDetail,
} from "./sales";

// ---------------------------------------------------------------------------
// the order form
// ---------------------------------------------------------------------------

export interface SalesLineDraft {
  /** Local row identity; never sent. */
  rowId: number;
  itemId: string;
  /** The item's name, for a draft whose item is not in the list. */
  itemName: string;
  /** Tracked in stock, so the line is delivered from a warehouse. */
  stock: boolean;
  description: string;
  uom: string;
  quantity: string;
  unitPrice: string;
  discount: string;
  /** No field for it: held so that editing a draft does not erase it. */
  taxCode: string | null;
}

export interface SalesOrderForm {
  partyId: string;
  orderDate: string;
  requestedDate: string;
  reference: string;
  warehouseId: string;
  reserveStock: boolean;
  memo: string;
  lines: SalesLineDraft[];
}

export const blankSalesLine = (rowId: number): SalesLineDraft => ({
  rowId,
  itemId: "",
  itemName: "",
  stock: false,
  description: "",
  uom: "",
  quantity: "1",
  unitPrice: "",
  discount: "",
  taxCode: null,
});

export function salesFormOf(draft: SalesOrderDetail): SalesOrderForm {
  return {
    partyId: draft.party_id,
    orderDate: draft.order_date,
    requestedDate: draft.requested_date ?? "",
    reference: draft.order_ref ?? "",
    warehouseId: draft.warehouse_id ?? "",
    reserveStock: draft.reserve_stock,
    memo: draft.memo ?? "",
    lines: draft.lines.length
      ? draft.lines.map((line, rowId) => ({
          rowId,
          itemId: line.catalog_item_id ?? "",
          itemName: line.item_name ?? line.description,
          stock: line.stock_linked,
          description: line.description,
          uom: line.uom_code ?? "",
          quantity: line.ordered_qty,
          unitPrice: line.unit_price,
          discount: line.discount_percent === "0" ? "" : line.discount_percent,
          taxCode: line.tax_code,
        }))
      : [blankSalesLine(0)],
  };
}

export interface SalesLineErrors {
  description?: string;
  quantity?: string;
  unitPrice?: string;
  discount?: string;
  uom?: string;
}

export interface SalesOrderErrors {
  customer?: string;
  orderDate?: string;
  reference?: string;
  warehouse?: string;
  memo?: string;
  lines: Array<SalesLineErrors | undefined>;
}

const quantityOf = (text: string): Dec | null => {
  const value = parseDec(text);
  return value && isPositive(value) ? value : null;
};

const discountOf = (text: string): Dec | null => {
  if (!text.trim()) return ZERO;
  const value = parseDec(text);
  return value && value.scale <= 6 && !isOver(value, { units: 100n, scale: 0 })
    ? value
    : null;
};

function validateLine(line: SalesLineDraft): SalesLineErrors | undefined {
  const errors: SalesLineErrors = {};
  const description = line.description.trim();
  if (!description) errors.description = "Describe what you are selling.";
  else if (description.length > 512)
    errors.description = "Use up to 512 characters.";
  if (!quantityOf(line.quantity))
    errors.quantity = "Enter a quantity above zero, up to 8 decimals.";
  if (!parseDec(line.unitPrice))
    errors.unitPrice = "Enter a price such as 12 or 12.50.";
  if (!discountOf(line.discount))
    errors.discount = "Enter a percentage from 0 to 100.";
  if (line.uom.trim().length > 32) errors.uom = "Use up to 32 characters.";
  return Object.keys(errors).length ? errors : undefined;
}

export function validateSalesOrder(form: SalesOrderForm): SalesOrderErrors {
  const errors: SalesOrderErrors = { lines: form.lines.map(validateLine) };
  if (!form.partyId) errors.customer = "Choose a customer.";
  if (!form.orderDate) errors.orderDate = "Enter a date.";
  if (form.reference.trim().length > 127)
    errors.reference = "Use up to 127 characters.";
  if (form.reserveStock && !form.warehouseId)
    errors.warehouse = "Choose the warehouse the stock is reserved at.";
  if (form.memo.trim().length > 1024)
    errors.memo = "Use up to 1,024 characters.";
  return errors;
}

export const hasSalesErrors = ({ lines, ...rest }: SalesOrderErrors): boolean =>
  Object.values(rest).some(Boolean) || lines.some(Boolean);

const rounded = (value: Dec): Dec => ({
  units: BigInt(decimalMoney(value).replace(".", "")),
  scale: 4,
});

/** `round4(quantity x price)` less `round4(that x percent / 100)`, the server's
 * rule. `null` until the numbers are readable. */
export function salesLineAmount(line: SalesLineDraft): Dec | null {
  const quantity = quantityOf(line.quantity);
  const price = parseDec(line.unitPrice);
  const discount = discountOf(line.discount);
  if (!quantity || !price || !discount) return null;
  const gross = rounded({
    units: quantity.units * price.units,
    scale: quantity.scale + price.scale,
  });
  const taken = rounded({
    units: gross.units * discount.units,
    scale: gross.scale + discount.scale + 2,
  });
  return sub(gross, taken);
}

/** The order's total as money text, or `null` while any line is unreadable. */
export function salesOrderTotal(lines: SalesLineDraft[]): string | null {
  let total = ZERO;
  for (const line of lines) {
    const amount = salesLineAmount(line);
    if (!amount) return null;
    total = add(total, amount);
  }
  return decimalMoney(total);
}

/** Quantities and prices go as typed: the server parses the exact text. */
export const salesOrderPayload = (
  form: SalesOrderForm,
  bookId: string,
): JsonRecord => ({
  book_id: bookId,
  party_id: form.partyId,
  order_ref: form.reference.trim() || null,
  order_date: form.orderDate,
  requested_date: form.requestedDate || null,
  warehouse_id: form.warehouseId || null,
  reserve_stock: form.reserveStock,
  memo: form.memo.trim() || null,
  lines: form.lines.map((line) => ({
    catalog_item_id: line.itemId || null,
    description: line.description.trim(),
    uom_code: line.uom.trim() || null,
    ordered_qty: line.quantity.trim(),
    unit_price: line.unitPrice.trim(),
    discount_percent: line.discount.trim() || "0",
    tax_code: line.taxCode,
  })),
});

export async function createSalesOrder(
  form: SalesOrderForm,
  bookId: string,
  key: string,
): Promise<string> {
  const out = await runSalesCommand(
    "sales.order.create",
    salesOrderPayload(form, bookId),
    key,
    bookId,
  );
  const order = (out.order ?? {}) as Record<string, unknown>;
  return String(order.sales_order_id ?? "");
}

/** Replaces a draft's terms and lines at the version the person read. */
export async function updateSalesOrder(
  form: SalesOrderForm,
  draft: SalesOrderDetail,
  key: string,
): Promise<string> {
  await runSalesCommand(
    "sales.order.update",
    {
      ...salesOrderPayload(form, draft.book_id),
      sales_order_id: draft.sales_order_id,
      expected_version: draft.row_version,
    },
    key,
    draft.book_id,
  );
  return draft.sales_order_id;
}

// ---------------------------------------------------------------------------
// delivering and returning
// ---------------------------------------------------------------------------

/** One quantity box: a line and the most it can take. */
export interface QuantityRow {
  id: string;
  label: string;
  unit: string | null;
  ceiling: Dec;
}

export const deliveryRows = (lines: readonly SalesLine[]): QuantityRow[] =>
  lines
    .filter((line) => hasQuantity(line.outstanding))
    .map((line) => ({
      id: line.sales_line_id,
      label: line.description,
      unit: line.uom_code,
      ceiling: parseDec(line.outstanding) ?? ZERO,
    }));

/** Delivered less already returned. */
export const returnRows = (lines: readonly DeliveryLine[]): QuantityRow[] =>
  lines.flatMap((line) => {
    const left = sub(
      parseDec(line.qty) ?? ZERO,
      parseDec(line.returned_qty) ?? ZERO,
    );
    return isPositive(left)
      ? [
          {
            id: line.delivery_line_id,
            label: line.description ?? line.item_name ?? "Line",
            unit: line.uom_code,
            ceiling: left,
          },
        ]
      : [];
  });

export function quantityError(
  text: string,
  row: QuantityRow,
  over: string,
): string | null {
  if (!text.trim()) return null;
  const quantity = quantityOf(text);
  if (!quantity) return "Enter a number above zero, up to 8 decimals.";
  return isOver(quantity, row.ceiling)
    ? `Only ${formatQty(row.ceiling)} ${over}.`
    : null;
}

/** The rows with a quantity entered, as the command takes it. */
export const chosenQuantities = (
  rows: readonly QuantityRow[],
  entries: Record<string, string>,
): Array<{ row: QuantityRow; qty: string }> =>
  rows.flatMap((row) => {
    const quantity = quantityOf(entries[row.id] ?? "");
    return quantity ? [{ row, qty: formatQty(quantity) }] : [];
  });

export interface DeliveryResult {
  deliveryRef: string;
  lines: number;
  /** The cost of each stock line that moved, as money text. */
  values: string[];
  released: number;
  deduplicated: boolean;
}

function deliveryResult(out: Record<string, unknown>): DeliveryResult {
  const delivery = (out.delivery ?? {}) as Record<string, unknown>;
  const lines = Array.isArray(out.lines)
    ? (out.lines as Record<string, unknown>[])
    : [];
  return {
    deliveryRef: String(delivery.delivery_ref ?? ""),
    lines: lines.length,
    values: lines.flatMap((line) =>
      typeof line.value === "string" ? [line.value] : [],
    ),
    released: Array.isArray(out.released) ? out.released.length : 0,
    deduplicated: out.deduplicated === true,
  };
}

export async function recordDelivery(
  input: {
    sales_order_id: string;
    book_id: string;
    /** `null` numbers the delivery after its order. */
    delivery_ref: string | null;
    delivery_date: string;
    warehouse_id: string;
    /** Free a reservation held at another place, in the same action. */
    release_reservations: boolean;
    lines: {
      sales_line_id: string;
      qty: string;
      location_id: string | null;
    }[];
  },
  key: string,
): Promise<DeliveryResult> {
  return deliveryResult(
    await runSalesCommand(
      "sales.delivery.record",
      { ...input },
      key,
      input.book_id,
    ),
  );
}

export async function returnDelivery(
  input: {
    delivery_id: string;
    book_id: string;
    delivery_ref: string | null;
    return_date: string;
    lines: { delivery_line_id: string; qty: string }[];
  },
  key: string,
): Promise<DeliveryResult> {
  return deliveryResult(
    await runSalesCommand(
      "sales.delivery.return",
      { ...input },
      key,
      input.book_id,
    ),
  );
}

/** What was recorded, from the server's own result. `money` words an exact
 * amount in the books' currency. */
export function deliveredSentence(
  result: DeliveryResult,
  kind: "delivery" | "return",
  money: (amount: string) => string,
): string {
  if (result.deduplicated) return `${result.deliveryRef} was already recorded.`;
  const noun = kind === "delivery" ? "Delivery" : "Return";
  const lines = `${result.lines} ${result.lines === 1 ? "line" : "lines"}`;
  const cost = result.values.reduce(
    (sum, value) => add(sum, parseDec(value) ?? ZERO),
    ZERO,
  );
  const posted = result.values.length
    ? ` Cost of goods sold of ${money(decimalMoney(cost))} was ${kind === "delivery" ? "posted" : "reversed"}.`
    : "";
  const freed = result.released
    ? ` ${result.released} ${result.released === 1 ? "reservation was" : "reservations were"} released.`
    : "";
  return `${noun} ${result.deliveryRef} recorded: ${lines}.${posted}${freed}`;
}
