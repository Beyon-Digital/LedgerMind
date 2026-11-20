//! The arithmetic and rules behind billing from a purchase order and matching a
//! bill to one. Quantities and money are exact decimal text (`../inventory/decimal`),
//! never a binary float. The server decides every match: it computes the
//! variances and applies the tolerance. What is computed here is only the preview
//! a person reads before sending, worked out the way the server does it (the
//! price variance is the difference from the order price as a percentage of that
//! price, in either direction; the quantity variance is the gap, in either
//! direction, between what the bill claims and what the receipts fund, as a
//! percentage of the claim), compared exactly
//! with no rounding, so a preview never disagrees with the server about a close
//! call.

import {
  QTY_SCALE,
  add,
  compare,
  formatQty,
  fromInt,
  mul,
  parseDec,
  ratio,
  sign,
  sub,
  ZERO,
  type Dec,
} from "../inventory/decimal";
import type {
  BillLine,
  FundableReceiptLine,
  MatchLineInput,
  MatchMode,
  MatchPolicy,
} from "./matchApi";
import type { PoLineRow, PurchaseOrderRow } from "./purchasesApi";

const HUNDRED = fromInt(100);

/** A quantity from the server's decimal text; `ZERO` for anything unreadable. */
export function qty(text: string | null | undefined): Dec {
  return (text ? parseDec(text, QTY_SCALE) : null) ?? ZERO;
}

function minimum(a: Dec, b: Dec): Dec {
  return compare(a, b) <= 0 ? a : b;
}

function positive(a: Dec): Dec {
  return sign(a) > 0 ? a : ZERO;
}

function absolute(a: Dec): Dec {
  return sign(a) < 0 ? { units: -a.units, scale: a.scale } : a;
}

// ---------------------------------------------------------------------------
// Bill from purchase order
// ---------------------------------------------------------------------------

const REF_PREFIX = "po-line:";

/** The reference a bill line carries to the order line it bills. */
export function poLineRef(poLineId: string): string {
  return `${REF_PREFIX}${poLineId}`;
}

/** The order line a bill line's reference names, or `null` for any other text. */
export function poLineIdOf(ref: string | null | undefined): string | null {
  return ref?.startsWith(REF_PREFIX) ? ref.slice(REF_PREFIX.length) || null : null;
}

/** What is held and not yet billed on an order line: received, net of returns,
 * less what bills have taken. */
export function billableQty(line: Pick<PoLineRow, "net_received" | "billed_qty">): Dec {
  return positive(sub(qty(line.net_received), qty(line.billed_qty)));
}

/** The order lines a bill can still be raised for. */
export function billableLines(lines: readonly PoLineRow[]): PoLineRow[] {
  return lines.filter((line) => sign(billableQty(line)) > 0);
}

/** The whole held quantity of the line was booked to goods received not
 * invoiced when it was received, so a bill for it belongs on that account. A
 * line received any other way (a receipt recorded on its own) booked nothing
 * there, and billing it to that account would take more out than went in. */
export function grniFullyBooked(line: Pick<PoLineRow, "net_received" | "grni_qty">): boolean {
  const held = qty(line.net_received);
  return sign(held) > 0 && compare(qty(line.grni_qty), held) >= 0;
}

/** One line of a bill raised from an order. */
export interface OrderBillLine {
  poLineId: string;
  description: string;
  /** Received and not yet billed, exact. */
  quantity: string;
  /** The order's price, exact. */
  unitPrice: string;
  catalogItemId: string | null;
  uomCode: string | null;
  sourceLineRef: string;
  /** Post to goods received not invoiced. When false the person chooses the
   * account, because nothing was booked there for these goods. */
  toGrni: boolean;
}

export function orderBillLines(lines: readonly PoLineRow[]): OrderBillLine[] {
  return billableLines(lines).map((line) => ({
    poLineId: line.po_line_id,
    description: line.description,
    quantity: formatQty(billableQty(line)),
    unitPrice: line.unit_price,
    catalogItemId: line.catalog_item_id,
    uomCode: line.uom_code,
    sourceLineRef: poLineRef(line.po_line_id),
    toGrni: grniFullyBooked(line),
  }));
}

/** Orders a bill can be raised from or matched to: goods have arrived, and for a
 * match the currency is the bill's. */
const BILLABLE = new Set(["PARTIALLY_RECEIVED", "RECEIVED", "CLOSED"]);

export function billableOrders(
  orders: readonly PurchaseOrderRow[],
  currency?: string,
): PurchaseOrderRow[] {
  return orders.filter(
    (order) => BILLABLE.has(order.lifecycle) && (!currency || order.currency === currency),
  );
}

// ---------------------------------------------------------------------------
// Matching a bill
// ---------------------------------------------------------------------------

export interface LineEntry {
  /** The order line this bill line is matched to, or `null` for not matched. */
  poLineId: string | null;
  mode: MatchMode;
  /** Three-way: the quantity text taken from each receipt line, by id. */
  allocations: Record<string, string>;
}

/** Entries by bill line id. */
export type Entries = Record<string, LineEntry>;

/** Start each bill line on the order line it names (a bill raised from the order
 * does), else on nothing. */
export function initialEntries(
  billLines: readonly BillLine[],
  orderLines: readonly PoLineRow[],
): Entries {
  const known = new Set(orderLines.map((l) => l.po_line_id));
  const out: Entries = {};
  const taken = new Set<string>();
  for (const line of billLines) {
    const named = poLineIdOf(line.source_line_ref);
    const poLineId = named && known.has(named) && !taken.has(named) ? named : null;
    if (poLineId) taken.add(poLineId);
    out[line.line_id] = { poLineId, mode: "TWO_WAY", allocations: {} };
  }
  return out;
}

export interface LinePreview {
  /** What stops this line being matched, in words, or `null`. */
  problem: string | null;
  /** The quantity receipts would fund. */
  funded: Dec;
  /** What the bill claims that is not funded. */
  shortfall: Dec;
  /** What is funded beyond what the bill claims (a three-way match can take
   * more from receipts than the bill's quantity). */
  excess: Dec;
  /** Bill price less order price, exact. */
  priceDifference: Dec;
  /** The price difference as a percentage of the order price, two places. */
  pricePercent: Dec | null;
  /** The quantity gap (shortfall or excess) as a percentage of the claim, two places. */
  qtyPercent: Dec;
  priceOutside: boolean;
  qtyOutside: boolean;
}

const NO_POLICY: Pick<MatchPolicy, "price_tolerance_pct" | "qty_tolerance_pct"> = {
  price_tolerance_pct: "0",
  qty_tolerance_pct: "0",
};

/** What matching one bill line would do, from the order line's quantities, the
 * receipt lines that can still fund it and the tolerance. With no policy set,
 * the tolerance is zero. */
export function previewLine(input: {
  billLine: BillLine;
  entry: LineEntry;
  orderLine: PoLineRow;
  receiptLines: readonly FundableReceiptLine[];
  policy: Pick<MatchPolicy, "price_tolerance_pct" | "qty_tolerance_pct"> | null;
}): LinePreview {
  const { billLine, entry, orderLine, receiptLines } = input;
  const policy = input.policy ?? NO_POLICY;
  const declared = qty(billLine.quantity);
  const available = billableQty(orderLine);

  let funded: Dec;
  let problem: string | null = null;
  if (entry.mode === "THREE_WAY") {
    const chosen = receiptLines.filter((r) => r.po_line_id === orderLine.po_line_id);
    funded = ZERO;
    for (const receipt of chosen) {
      const text = (entry.allocations[receipt.receipt_line_id] ?? "").trim();
      if (!text) continue;
      const value = parseDec(text, QTY_SCALE);
      if (!value || sign(value) <= 0) {
        problem = "Enter a quantity above zero for each receipt line you use.";
        continue;
      }
      if (compare(value, qty(receipt.free)) > 0) {
        problem = `Receipt ${receipt.receipt_ref} has only ${receipt.free} left to bill.`;
        continue;
      }
      funded = add(funded, value);
    }
    if (!problem && sign(funded) === 0) {
      problem = "Choose the quantity to take from at least one receipt line.";
    } else if (!problem && compare(funded, available) > 0) {
      problem = `Only ${formatQty(available)} of this order line is received and not yet billed.`;
    }
  } else {
    funded = minimum(declared, available);
    if (sign(funded) === 0) {
      problem = "Nothing received on this order line is left to bill.";
    }
  }

  const shortfall = positive(sub(declared, funded));
  const excess = positive(sub(funded, declared));
  const gap = add(shortfall, excess);
  const poPrice = qty(orderLine.unit_price);
  const priceDifference = sub(qty(billLine.unit_price), poPrice);
  const pricePercent =
    sign(poPrice) > 0 ? ratio(mul(absolute(priceDifference), HUNDRED), poPrice, 2) : null;
  const qtyPercent = sign(declared) > 0 ? ratio(mul(gap, HUNDRED), declared, 2) : ZERO;

  // Exact: variance% > tolerance%  <=>  |diff| * 100 > tolerance * basis.
  const priceTolerance = qty(policy.price_tolerance_pct);
  const qtyTolerance = qty(policy.qty_tolerance_pct);
  const priceOutside =
    sign(poPrice) > 0
      ? compare(mul(absolute(priceDifference), HUNDRED), mul(priceTolerance, poPrice)) > 0
      : sign(priceDifference) !== 0;
  const qtyOutside =
    sign(declared) > 0 && compare(mul(gap, HUNDRED), mul(qtyTolerance, declared)) > 0;

  return {
    problem,
    funded,
    shortfall,
    excess,
    priceDifference,
    pricePercent,
    qtyPercent,
    priceOutside,
    qtyOutside,
  };
}

/** What the person is told before sending: how many lines are matched, what
 * stops the match, and whether any matched line will wait for an approver. */
export interface MatchChecks {
  matched: number;
  problems: string[];
  /** At least one matched line is outside the tolerance. */
  willWait: boolean;
}

export function matchChecks(input: {
  billLines: readonly BillLine[];
  entries: Entries;
  orderLines: readonly PoLineRow[];
  receiptLines: readonly FundableReceiptLine[];
  policy: Pick<MatchPolicy, "price_tolerance_pct" | "qty_tolerance_pct"> | null;
}): MatchChecks {
  const byId = new Map(input.orderLines.map((l) => [l.po_line_id, l]));
  const problems: string[] = [];
  const used = new Set<string>();
  let matched = 0;
  let willWait = false;
  for (const billLine of input.billLines) {
    const entry = input.entries[billLine.line_id];
    const orderLine = entry?.poLineId ? byId.get(entry.poLineId) : undefined;
    if (!entry || !orderLine) continue;
    matched += 1;
    if (used.has(orderLine.po_line_id)) {
      problems.push(`"${orderLine.description}" is matched to more than one bill line.`);
      continue;
    }
    used.add(orderLine.po_line_id);
    const preview = previewLine({
      billLine,
      entry,
      orderLine,
      receiptLines: input.receiptLines,
      policy: input.policy,
    });
    if (preview.problem) problems.push(`${billLine.description}: ${preview.problem}`);
    else if (preview.priceOutside || preview.qtyOutside) willWait = true;
  }
  if (matched === 0) problems.push("Choose an order line for at least one line of the bill.");
  return { matched, problems, willWait };
}

/** The `procurement.match.apply` lines for the entries that are matched. */
export function matchLineInputs(
  billLines: readonly BillLine[],
  entries: Entries,
): MatchLineInput[] {
  const out: MatchLineInput[] = [];
  for (const billLine of billLines) {
    const entry = entries[billLine.line_id];
    if (!entry?.poLineId) continue;
    out.push({
      bill_line_id: billLine.line_id,
      po_line_id: entry.poLineId,
      mode: entry.mode,
      allocations:
        entry.mode === "THREE_WAY"
          ? Object.entries(entry.allocations)
              .filter(([, text]) => text.trim() !== "")
              .map(([receipt_line_id, text]) => ({ receipt_line_id, qty: text.trim() }))
          : [],
    });
  }
  return out;
}

/** A percentage as it is read ("4.5%"): trailing zeros dropped. */
export function percentText(value: Dec | null): string {
  return value ? `${formatQty(value)}%` : "not available";
}

/** The server's percentage text ("4.500000") as a person reads it. */
export function serverPercent(text: string): string {
  const parsed = parseDec(text, 6);
  return parsed ? `${formatQty(parsed)}%` : text;
}
