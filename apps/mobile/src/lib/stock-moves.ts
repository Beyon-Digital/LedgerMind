//! Stock coming in, being counted and moving between warehouses: the same
//! commands as the web's `inventory/stockApi`. Quantities and costs are exact
//! decimal text; the one difference worked out here uses whole numbers.

import { MONEY_SCALE, ZERO, add, formatMoney, parseDec, sign } from "./decimal";
import { runSalesCommand as run } from "./sales";

const DECIMAL = /^(-?)(\d+)(?:\.(\d+))?$/;

/** What a person typed, as a plain quantity; null when it is not one. */
export function quantityOf(text: string): string | null {
  const value = text.trim().replace(/,/g, "");
  return /^\d+(\.\d{1,6})?$/.test(value) ? value : null;
}

export const isPositive = (quantity: string): boolean =>
  /[1-9]/.test(quantity) && !quantity.startsWith("-");

/** `a - b` exactly, whatever their decimals, with no trailing zeros. */
export function difference(a: string, b: string): string {
  const parts = [a, b].map((text) => DECIMAL.exec(text.trim()));
  if (!parts[0] || !parts[1]) throw new Error("Not a quantity.");
  const places = Math.max(parts[0][3]?.length ?? 0, parts[1][3]?.length ?? 0);
  const [left, right] = parts.map((part) => {
    const digits = part![2]! + (part![3] ?? "").padEnd(places, "0");
    return BigInt(digits) * (part![1] ? -1n : 1n);
  }) as [bigint, bigint];
  const out = left - right;
  const digits = (out < 0n ? -out : out).toString().padStart(places + 1, "0");
  const whole = digits.slice(0, digits.length - places);
  const fraction = places
    ? digits.slice(digits.length - places).replace(/0+$/, "")
    : "";
  return `${out < 0n ? "-" : ""}${whole}${fraction ? `.${fraction}` : ""}`;
}

/** Stock in with no purchase order: opening stock or a manual receipt. */
export const receiveStock = (
  input: {
    item_id: string;
    warehouse_id: string;
    qty: string;
    unit_cost: string;
    offset_account_number: string;
    accounting_date: string;
    book_id: string;
  },
  key: string,
) =>
  run(
    "inventory.receipt",
    {
      ...input,
      location_id: null,
      uom: null,
      source_document_id: null,
      source_line_id: null,
      is_return: false,
    },
    key,
    input.book_id,
  );

/** A count. It carries the balance version it was worked out from, so it never
 * applies to stock it did not see. */
export const countStock = (
  input: {
    item_id: string;
    warehouse_id: string;
    location_id: string | null;
    qty_delta: string;
    offset_account_number: string;
    accounting_date: string;
    book_id: string;
    expected_balance_version: number | null;
  },
  key: string,
) =>
  run(
    "inventory.adjust",
    {
      ...input,
      kind: "QTY",
      value_delta: null,
      reason: "Stock count",
      source_document_id: null,
      source_movement_id: null,
    },
    key,
    input.book_id,
  );

/** Stock leaves one warehouse and waits in transit for the other. */
export const sendStock = (
  input: {
    item_id: string;
    from_warehouse_id: string;
    to_warehouse_id: string;
    qty: string;
    dispatch_date: string;
    book_id: string;
  },
  key: string,
) =>
  run(
    "inventory.transfer.dispatch",
    {
      ...input,
      from_location_id: null,
      to_location_id: null,
      uom: null,
      source_document_id: null,
    },
    key,
    input.book_id,
  );

/** All that is still in transit arrives. */
export const receiveTransfer = (
  transferId: string,
  receive_date: string,
  bookId: string | null,
  key: string,
) =>
  run(
    "inventory.transfer.receive",
    { transfer_id: transferId, qty: null, receive_date },
    key,
    bookId,
  );

/** What is still in transit goes back to where it left. */
export const cancelTransfer = (
  transferId: string,
  cancel_date: string,
  bookId: string | null,
  key: string,
) =>
  run(
    "inventory.transfer.cancel",
    { transfer_id: transferId, cancel_date },
    key,
    bookId,
  );

/** Changes what held stock is worth and leaves its quantity alone. It carries
 * the balance version the person saw. */
export const revalueStock = (
  input: {
    item_id: string;
    warehouse_id: string;
    location_id: string | null;
    value_delta: string;
    offset_account_number: string;
    accounting_date: string;
    book_id: string;
    reason: string;
    expected_balance_version: number | null;
  },
  key: string,
) =>
  run(
    "inventory.adjust",
    {
      ...input,
      kind: "VALUE",
      qty_delta: null,
      source_document_id: null,
      source_movement_id: null,
    },
    key,
    input.book_id,
  );

/** What a change of value comes to, or what is wrong with it. */
export function revaluation(
  text: string,
  held: string,
): { change: string; after: string } | { problem: string | null } {
  if (!text.trim()) return { problem: null };
  const change = parseDec(text.trim().replace(/,/g, ""), MONEY_SCALE, true);
  if (!change || sign(change) === 0)
    return {
      problem:
        "Enter an amount other than zero. Use a minus sign to take value off.",
    };
  const after = add(parseDec(held, MONEY_SCALE, true) ?? ZERO, change);
  if (sign(after) < 0)
    return { problem: "That would take the stock’s value below zero." };
  return { change: formatMoney(change), after: formatMoney(after) };
}
