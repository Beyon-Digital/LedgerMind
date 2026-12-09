//! Pure rules for receiving, putting into stock and returning goods (inventory
//! spec S4): which lines of an order are stock lines and which are only booked,
//! how much of each can still be received or returned, and the checks and exact
//! totals of the three forms. Nothing here touches the network and nothing uses
//! a binary float: quantities and money are `BigInt` decimals that follow the
//! server's rounding (money to four places, halves to even).

import {
  QTY_SCALE,
  ZERO,
  add,
  compare,
  formatMoney,
  formatQty,
  inboundValue,
  parseDec,
  sign,
  sub,
  type Dec,
} from "../inventory/decimal";
import type { PutIntoStockInput, PoLineRow, ReceiptLineRow, ReceiptRow } from "./purchasesApi";
import { formatAmount } from "@finops/api-client";

export const REFERENCE_MAX = 127;

/** Goods that are tracked in stock go into a warehouse; every other line (goods
 * that are not stock items, and services) is only booked to its own account. */
export function isStockLine(line: Pick<PoLineRow, "line_kind" | "stock_linked">): boolean {
  return line.line_kind === "GOODS" && line.stock_linked;
}

const decimal = (text: string): Dec => parseDec(text, QTY_SCALE) ?? ZERO;

/** What is still on order and not yet received: the server's own figure. */
export function stillOnOrder(line: Pick<PoLineRow, "outstanding">): Dec {
  return decimal(line.outstanding);
}

/** What can go back to the vendor: what is held (received less returned) and has
 * not been billed. Billed goods are corrected on the bill, not returned here. */
export function returnable(
  line: Pick<PoLineRow, "line_kind" | "net_received" | "billed_qty">,
): Dec {
  if (line.line_kind !== "GOODS") return ZERO;
  const left = sub(decimal(line.net_received), decimal(line.billed_qty));
  return sign(left) > 0 ? left : ZERO;
}

/** The lines a person can receive against: anything with a quantity still on
 * order. */
export function receivableLines(lines: readonly PoLineRow[]): PoLineRow[] {
  return lines.filter((line) => sign(stillOnOrder(line)) > 0);
}

/** The lines a person can return: goods with something held that is unbilled. */
export function returnableLines(lines: readonly PoLineRow[]): PoLineRow[] {
  return lines.filter((line) => sign(returnable(line)) > 0);
}

/** Quantity text: a number above zero with at most eight decimals. A blank
 * entry means the line is not part of the document. */
export function entryQuantity(text: string): Dec | null {
  const parsed = parseDec(text, QTY_SCALE);
  return parsed && sign(parsed) > 0 ? parsed : null;
}

export function isBlank(text: string): boolean {
  return text.trim() === "";
}

export type Entries = Readonly<Record<string, string>>;

/** The sentence a quantity box shows, or `null` when it is fine or blank. */
export function entryError(text: string, ceiling: Dec | null): string | null {
  if (isBlank(text)) return null;
  const quantity = entryQuantity(text);
  if (!quantity) return "Enter a number above zero, up to 8 decimals.";
  if (ceiling && compare(quantity, ceiling) > 0) {
    return `Only ${formatQty(ceiling)} can be returned.`;
  }
  return null;
}

export interface Taken {
  line: PoLineRow;
  quantity: Dec;
}

/** The lines with a quantity entered, in the order's own order. */
export function taken(lines: readonly PoLineRow[], entries: Entries): Taken[] {
  return lines.flatMap((line) => {
    const quantity = entryQuantity(entries[line.po_line_id] ?? "");
    return quantity ? [{ line, quantity }] : [];
  });
}

/** The value one line of the document carries: quantity times the order price,
 * to four places (the receipt line's own value). */
export function lineValue(taken: Taken): Dec {
  return inboundValue(taken.quantity, decimal(taken.line.unit_price));
}

export interface DocumentPlan {
  /** The lines as the command takes them. */
  lines: { po_line_id: string; quantity: string }[];
  stockLines: number;
  otherLines: number;
  stockValue: Dec;
  otherValue: Dec;
}

export function documentPlan(chosen: readonly Taken[]): DocumentPlan {
  let stockValue = ZERO;
  let otherValue = ZERO;
  let stockLines = 0;
  let otherLines = 0;
  for (const entry of chosen) {
    if (isStockLine(entry.line)) {
      stockLines += 1;
      stockValue = add(stockValue, lineValue(entry));
    } else {
      otherLines += 1;
      otherValue = add(otherValue, lineValue(entry));
    }
  }
  return {
    lines: chosen.map((entry) => ({
      po_line_id: entry.line.po_line_id,
      quantity: formatQty(entry.quantity),
    })),
    stockLines,
    otherLines,
    stockValue,
    otherValue,
  };
}

/** The first line that is booked rather than stocked and has no account to book
 * it to. The server refuses such a line, so the form says so first. */
export function lineWithoutAccount(chosen: readonly Taken[]): PoLineRow | null {
  for (const entry of chosen) {
    if (!isStockLine(entry.line) && entry.line.account_id == null) return entry.line;
  }
  return null;
}

/** What a document needs from the person before it can be sent, as one error
 * per field. `null` is fine. */
export interface ReceiveChecks {
  reference: string | null;
  quantities: string | null;
  warehouse: string | null;
  account: string | null;
  lines: string | null;
}

export function referenceError(text: string, label: string): string | null {
  const reference = text.trim();
  if (!reference) return `Enter the ${label}.`;
  return reference.length <= REFERENCE_MAX ? null : `Use up to ${REFERENCE_MAX} characters.`;
}

export function receiveChecks(input: {
  reference: string;
  lines: readonly PoLineRow[];
  entries: Entries;
  warehouse: string | null;
  grniAccount: string | null;
}): ReceiveChecks {
  const chosen = taken(input.lines, input.entries);
  const anyBad = input.lines.some(
    (line) => entryError(input.entries[line.po_line_id] ?? "", null) != null,
  );
  const plan = documentPlan(chosen);
  const unbooked = lineWithoutAccount(chosen);
  return {
    reference: referenceError(input.reference, "delivery note reference"),
    quantities: anyBad
      ? "Check the quantities."
      : chosen.length === 0
        ? "Enter a quantity for at least one line."
        : null,
    warehouse: plan.stockLines > 0 && !input.warehouse ? "Choose a warehouse." : null,
    account: input.grniAccount ? null : "Choose an account.",
    lines: unbooked
      ? `${unbooked.description} has no account to book it to, so it cannot be received here.`
      : null,
  };
}

export function returnChecks(input: {
  reference: string;
  lines: readonly PoLineRow[];
  entries: Entries;
  grniAccount: string | null;
  adjustmentAccount: string | null;
}): {
  reference: string | null;
  quantities: string | null;
  account: string | null;
  adjustment: string | null;
} {
  const chosen = taken(input.lines, input.entries);
  const anyBad = input.lines.some(
    (line) => entryError(input.entries[line.po_line_id] ?? "", returnable(line)) != null,
  );
  const plan = documentPlan(chosen);
  return {
    reference: referenceError(input.reference, "return note reference"),
    quantities: anyBad
      ? "Check the quantities."
      : chosen.length === 0
        ? "Enter a quantity for at least one line."
        : null,
    account: input.grniAccount ? null : "Choose an account.",
    adjustment: plan.stockLines > 0 && !input.adjustmentAccount ? "Choose an account." : null,
  };
}

/** The sentence under a receipt once it is recorded, said from what was sent. */
export function receivedSentence(
  reference: string,
  plan: DocumentPlan,
  result: { lifecycle: string; deduplicated: boolean },
): string {
  if (result.deduplicated) {
    return `${reference} was already recorded.`;
  }
  if (result.lifecycle === "PENDING_TOLERANCE") {
    return `Recorded ${reference}: waiting for approval.`;
  }
  return `Received ${reference}: ${stockPhrase(plan)}.`;
}

function count(n: number, one: string, many: string): string {
  return `${n} ${n === 1 ? one : many}`;
}

function stockPhrase(plan: DocumentPlan): string {
  const parts: string[] = [];
  if (plan.stockLines > 0) {
    parts.push(`${count(plan.stockLines, "line", "lines")} into stock`);
  }
  if (plan.otherLines > 0) {
    parts.push(`${count(plan.otherLines, "line", "lines")} booked`);
  }
  return parts.join(", ") || "recorded";
}

export function returnedSentence(reference: string, plan: DocumentPlan): string {
  const parts: string[] = [];
  if (plan.stockLines > 0) parts.push(`${count(plan.stockLines, "line", "lines")} out of stock`);
  if (plan.otherLines > 0) parts.push(`${count(plan.otherLines, "line", "lines")} unbooked`);
  return `Returned ${reference}: ${parts.join(", ") || "recorded"}.`;
}

// ---------------------------------------------------------------------------
// putting an approved receipt into stock
// ---------------------------------------------------------------------------

export function isPutIntoStockCandidate(
  receipt: Pick<ReceiptRow, "doc_kind" | "lifecycle" | "stocked">,
): boolean {
  return receipt.doc_kind === "RECEIPT" && receipt.lifecycle === "POSTED" && !receipt.stocked;
}

export interface PutPlan {
  lines: PutIntoStockInput["lines"];
  accrueOnly: string[];
  stockValue: Dec;
  otherValue: Dec;
  /** The first receipt line that is booked and has no account to book it to. */
  withoutAccount: PoLineRow | null;
  /** A line whose order line is not in the list (the page is out of date). */
  missing: boolean;
}

/** How an approved receipt is put into stock: its stock lines into the chosen
 * warehouse, every other line booked to its order line's account. */
export function putPlan(
  receiptLines: readonly ReceiptLineRow[],
  orderLines: readonly PoLineRow[],
): PutPlan {
  const byId = new Map(orderLines.map((line) => [line.po_line_id, line]));
  const lines: PutIntoStockInput["lines"] = [];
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
        location_id: null,
        uom: orderLine.uom_code,
      });
      stockValue = add(stockValue, value);
    } else {
      accrueOnly.push(receiptLine.receipt_line_id);
      otherValue = add(otherValue, value);
      if (orderLine.account_id == null && withoutAccount == null) withoutAccount = orderLine;
    }
  }
  return { lines, accrueOnly, stockValue, otherValue, withoutAccount, missing };
}

export function putSentence(reference: string, plan: PutPlan): string {
  const parts: string[] = [];
  if (plan.lines.length > 0) parts.push(`${count(plan.lines.length, "line", "lines")} into stock`);
  if (plan.accrueOnly.length > 0) {
    parts.push(`${count(plan.accrueOnly.length, "line", "lines")} booked`);
  }
  return `${reference}: ${parts.join(", ") || "recorded"}.`;
}

/** An exact money value as the screens show it, in the order's currency. */
export function money(value: Dec, currency: string | null): string {
  return formatAmount(formatMoney(value), currency);
}
