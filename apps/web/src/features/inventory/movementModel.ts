//! The arithmetic and validation behind the stock movement dialogs, kept apart
//! from the screens so it can be tested on its own. Every number is exact
//! decimal text on the way in and out; the previews follow the server's
//! rounding (`./decimal`), so what a person reads before submitting is what the
//! server records.

import {
  QTY_SCALE,
  MONEY_SCALE,
  add,
  compare,
  formatMoney,
  formatQty,
  inboundValue,
  negate,
  outboundValue,
  parseDec,
  sign,
  sub,
  type Dec,
} from "./decimal";
import type { BalanceReading } from "./movementData";
import type { MovementResult } from "./stockApi";
import { formatAmount } from "@finops/api-client";

/** Quantity text: a positive number with at most eight decimals. */
export function parseQuantity(text: string): Dec | null {
  const parsed = parseDec(text, QTY_SCALE);
  return parsed && sign(parsed) > 0 ? parsed : null;
}

export function quantityError(text: string, label = "quantity"): string | null {
  if (!text.trim()) return `Enter the ${label}.`;
  return parseQuantity(text)
    ? null
    : `Enter the ${label} as a number above zero, up to 8 decimals.`;
}

/** A quantity that is allowed to be zero (a count of an empty shelf). */
export function parseCounted(text: string): Dec | null {
  return parseDec(text, QTY_SCALE);
}

export function countedError(text: string): string | null {
  if (!text.trim()) return "Enter the quantity you counted.";
  return parseCounted(text) ? null : "Enter the count as a number, zero or more, up to 8 decimals.";
}

/** Unit cost text: zero or more with at most four decimals (money). */
export function parseUnitCost(text: string): Dec | null {
  return parseDec(text, MONEY_SCALE);
}

export function unitCostError(text: string): string | null {
  if (!text.trim()) return "Enter the cost of one unit.";
  return parseUnitCost(text) ? null : "Enter the cost as a number, zero or more, up to 4 decimals.";
}

/** A signed amount of money other than zero, at most four decimals. */
export function parseValueChange(text: string): Dec | null {
  const parsed = parseDec(text, MONEY_SCALE, true);
  return parsed && sign(parsed) !== 0 ? parsed : null;
}

export function valueChangeError(text: string): string | null {
  if (!text.trim()) return "Enter how much the value changes by.";
  return parseValueChange(text)
    ? null
    : "Enter an amount other than zero, up to 4 decimals. Use a minus sign to take value off.";
}

export const REASON_MAX = 200;

export function reasonError(text: string): string | null {
  const reason = text.trim();
  if (!reason) return "Say why, in a few words.";
  return reason.length <= REASON_MAX ? null : `Use up to ${REASON_MAX} characters.`;
}

/** What the stock looks like after a movement. */
export interface Outcome {
  /** On-hand quantity after. */
  quantityAfter: Dec;
  /** Stock value after. */
  valueAfter: Dec;
  /** The value this movement adds (positive) or removes (negative). */
  valueChange: Dec;
}

export function receiptOutcome(reading: BalanceReading, qty: Dec, unitCost: Dec): Outcome {
  const valueChange = inboundValue(qty, unitCost);
  return {
    quantityAfter: add(reading.quantity, qty),
    valueAfter: add(reading.value, valueChange),
    valueChange,
  };
}

/** The difference between what was counted and what the balance says, and what
 * that difference is worth at the balance's current unit cost. */
export interface CountOutcome extends Outcome {
  difference: Dec;
}

export function countOutcome(reading: BalanceReading, counted: Dec): CountOutcome {
  const difference = sub(counted, reading.quantity);
  const valueChange =
    sign(difference) >= 0
      ? inboundValue(difference, reading.unitCost)
      : negate(outboundValue(negate(difference), reading.quantity, reading.value));
  return {
    difference,
    quantityAfter: counted,
    valueAfter: add(reading.value, valueChange),
    valueChange,
  };
}

/** Stock that can leave: on hand less what is reserved for a demand. */
export function available(reading: BalanceReading): Dec {
  return sub(reading.quantity, reading.reserved);
}

/** Taking `qty` out of the balance (a write-off or a move). */
export function outflowOutcome(reading: BalanceReading, qty: Dec): Outcome {
  const removed = outboundValue(qty, reading.quantity, reading.value);
  return {
    quantityAfter: sub(reading.quantity, qty),
    valueAfter: sub(reading.value, removed),
    valueChange: negate(removed),
  };
}

/** The sentence for a count below what is reserved, or `null`. Counting fewer
 * than the reserved quantity would take reserved stock out, which the server
 * refuses. */
export function countShortfall(reading: BalanceReading, counted: Dec, unit: string): string | null {
  if (compare(counted, reading.quantity) >= 0 || compare(counted, reading.reserved) >= 0) {
    return null;
  }
  return `${formatQty(reading.reserved)} ${unit} of this stock is reserved, so the count cannot be lower than that. Count at least ${formatQty(reading.reserved)} ${unit}, or release a reservation first.`;
}

/** Moving value on the balance with no change to its quantity. */
export function revaluationOutcome(reading: BalanceReading, change: Dec): Outcome {
  return {
    quantityAfter: reading.quantity,
    valueAfter: add(reading.value, change),
    valueChange: change,
  };
}

/** The sentence for an outflow that the balance cannot cover, or `null`. */
export function outflowShortfall(reading: BalanceReading, qty: Dec, unit: string): string | null {
  const room = available(reading);
  if (compare(qty, room) <= 0) return null;
  return sign(room) > 0
    ? `Only ${formatQty(room)} ${unit} is available. Lower the quantity.`
    : "None of this stock is available to take out.";
}

/** An exact money value as the screen shows it, plus a sign for a change. */
export function signedMoney(value: Dec, currency: string | null = null): string {
  const text = formatAmount(formatMoney(value), currency);
  return sign(value) > 0 ? `+${text}` : text;
}

/** Quantity as the server writes it, plus a sign for a change. */
export function signedQty(value: Dec): string {
  const text = formatQty(value);
  return sign(value) > 0 ? `+${text}` : text;
}

/** One sentence from the server's own result, shown once a movement is done. */
export function resultSentence(
  done: string,
  unit: string,
  result: MovementResult,
  currency: string | null = null,
): string {
  const quantity = parseDec(result.quantity, QTY_SCALE);
  const value = parseDec(result.value, MONEY_SCALE);
  if (!quantity || !value) return `${done}.`;
  return `${done}. On hand is now ${formatQty(quantity)} ${unit}, worth ${formatAmount(formatMoney(value), currency)}.`;
}
