//! Matching a bill to a purchase order: the reads, the two commands, and the
//! web's own rules (`features/purchases/{matchModel,matchErrors}`), kept word for
//! word so the two never disagree about a close call. The server decides every
//! match; what is worked out here is the preview a person reads first.

import {
  formatAmount,
  type CallOptions,
  type JsonRecord,
} from "@finops/api-client";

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
} from "./decimal";
import type { PoLineRow, PurchaseOrderRow } from "./purchase-orders";
import { readData, readItems } from "./purchases";
import { workspaceKeys } from "./query";
import { runSalesCommand } from "./sales";
import type { DocumentLine } from "../screens/money/api";

export type MatchStatus = "PENDING_TOLERANCE" | "APPLIED" | "REJECTED";
export type MatchMode = "TWO_WAY" | "THREE_WAY";

export interface BillMatch {
  match_id: string;
  bill_id: string;
  status: MatchStatus;
  vendor_reference: string;
  currency: string;
  breach_count: number;
}

export interface MatchLineRow {
  match_line_id: string;
  mode: MatchMode;
  bill_description: string | null;
  po_ref: string | null;
  po_line_seq: number;
  po_description: string;
  declared_qty: string;
  billed_qty: string;
  po_unit_price: string;
  bill_unit_price: string;
  price_variance: string;
  price_variance_pct: string;
  qty_variance: string;
  qty_variance_pct: string;
  tolerance_state: "WITHIN" | "BREACH";
}

/** A posted receipt line that can fund a bill, with what is left of it. */
export interface FundableReceiptLine {
  receipt_line_id: string;
  po_line_id: string;
  receipt_ref: string;
  doc_date: string;
  free: string;
}

export interface MatchPolicy {
  price_tolerance_pct: string;
  qty_tolerance_pct: string;
}

export type BillLine = Pick<
  DocumentLine,
  "line_id" | "description" | "quantity" | "unit_price" | "source_line_ref"
>;

export interface MatchLineInput {
  bill_line_id: string;
  po_line_id: string;
  mode: MatchMode;
  /** Three-way only: the exact quantity taken from each receipt line. */
  allocations: { receipt_line_id: string; qty: string }[];
}

/** Under the bills' own key, so whatever refreshes a bill refreshes its match. */
export const matchKeys = {
  root: (tenant: string) =>
    [...workspaceKeys.tenant(tenant), "money-out", "bill-match"] as const,
  ofBill: (tenant: string, billId: string) =>
    [...matchKeys.root(tenant), "bill", billId] as const,
  lines: (tenant: string, matchId: string) =>
    [...matchKeys.root(tenant), "lines", matchId] as const,
  part: (tenant: string, part: string, id: string) =>
    [...matchKeys.root(tenant), part, id] as const,
};

/** The match a bill carries: a bill is matched once. */
export async function getBillMatch(
  billId: string,
  options: CallOptions = {},
): Promise<BillMatch | null> {
  const page = await readItems<BillMatch>(
    "procurement/list_matches",
    { bill_id: billId, limit: 1 },
    options,
  );
  return page.items[0] ?? null;
}

export const listMatchLines = async (
  matchId: string,
  options: CallOptions = {},
) =>
  (
    await readItems<MatchLineRow>(
      "procurement/list_match_lines",
      { match_id: matchId, limit: 200 },
      options,
    )
  ).items;

export const listFundableReceiptLines = async (
  poId: string,
  options: CallOptions = {},
) =>
  (
    await readItems<FundableReceiptLine>(
      "procurement/list_receipt_lines",
      { po_id: poId, limit: 200 },
      options,
    )
  ).items;

/** The tolerance for a book, or null when none is set: then none is allowed. */
export const getMatchPolicy = async (
  bookId: string,
  options: CallOptions = {},
) =>
  (
    await readData<{ policy?: MatchPolicy | null }>(
      "procurement/match_policy",
      { book_id: bookId },
      options,
      bookId,
    )
  ).policy ?? null;

const statusOf = (out: JsonRecord): MatchStatus =>
  ((out.match as JsonRecord | undefined)?.status as MatchStatus | undefined) ??
  "APPLIED";

/** Inside the tolerance it is applied; outside it waits for an approver. */
export const applyBillMatch = async (
  billId: string,
  lines: MatchLineInput[],
  key: string,
  bookId: string | null,
): Promise<MatchStatus> =>
  statusOf(
    await runSalesCommand(
      "procurement.match.apply",
      { bill_id: billId, lines } as unknown as JsonRecord,
      key,
      bookId,
    ),
  );

export const decideBillMatch = async (
  matchId: string,
  decision: "APPROVE" | "REJECT",
  reason: string | null,
  key: string,
): Promise<MatchStatus> =>
  statusOf(
    await runSalesCommand(
      "procurement.match.decide",
      { match_id: matchId, decision, reason },
      key,
      null,
    ),
  );

/** A bill can be matched until it has been posted, rejected or cancelled. */
export const canMatchBill = (lifecycle: string): boolean =>
  ["RECEIVED", "SUBMITTED", "APPROVED"].includes(lifecycle);

const REFUSALS: ReadonlyArray<readonly [RegExp, string]> = [
  [
    /match_pending/,
    "This bill's match to the purchase order is waiting for a decision. An approver has to approve or reject the match before the bill can be posted.",
  ],
  [/lines_required/, "Choose an order line for at least one line of the bill."],
  [/bill_line_duplicated/, "A bill line can only be matched once."],
  [
    /po_line_duplicated|receipt_allocation_duplicated/,
    "An order line, and each receipt line under it, can be used for one bill line only. Match each order line to a single bill line.",
  ],
  [
    /bill_already_matched/,
    "This bill has already been matched to a purchase order. Go back and open it to see the match.",
  ],
  [
    /bill_not_matchable/,
    "This bill can no longer be matched, because it has been posted, rejected or cancelled.",
  ],
  [
    /po_bill_party_mismatch/,
    "That order is to a different vendor than this bill. Choose one of this vendor's orders.",
  ],
  [
    /po_bill_currency_mismatch/,
    "That order is in a different currency than this bill. Choose an order in the bill's currency.",
  ],
  [
    /po_bill_book_mismatch/,
    "That order belongs to a different accounting book than this bill. Choose another order.",
  ],
  [
    /po_not_matchable/,
    "That order is not open for billing. Only an order with goods received can be matched to a bill.",
  ],
  [
    /billable_exceeded/,
    "There is not enough received and unbilled quantity on that order line. Lower the quantity on the bill, or receive the goods first.",
  ],
  [
    /receipt_allocations_required/,
    "A three-way match needs the quantity to take from at least one receipt line.",
  ],
  [/allocation_qty_invalid/, "Each receipt quantity must be more than zero."],
  [
    /receipt_line_unknown|receipt_line_foreign/,
    "One of the receipt lines cannot fund this order line any more. Go back and open it and choose again.",
  ],
  [/declared_qty_invalid/, "A bill line to match needs a quantity above zero."],
  [
    /match_not_pending/,
    "This match has already been decided. Go back and open it to see where it stands.",
  ],
  [
    /decision_invalid/,
    "The decision was not understood. Go back and open it and try again.",
  ],
  [
    /proc_match_links:/,
    "That match could not be found. Go back and open it and try again.",
  ],
  [
    /proc_po_lines:/,
    "That order line could not be found. Go back and open it and try again.",
  ],
  [
    /proc_purchase_orders:/,
    "That order could not be found. Go back and open it and try again.",
  ],
  [
    /ap_bills:/,
    "That bill could not be found. Go back and open it and try again.",
  ],
  [
    /bill_line:/,
    "That bill line could not be found. Go back and open it and try again.",
  ],
  [
    /self_approval|separation/,
    "You entered this bill, so someone else has to decide its match. Ask another approver.",
  ],
  [/capability:/, "You do not have permission to do this."],
];

/** The sentence for a refused match, decision or post; null for a reason with
 * none, so the screen's own words are used. */
export function matchRefusal(error: unknown): string | null {
  const text = error instanceof Error ? error.message : "";
  return REFUSALS.find(([pattern]) => pattern.test(text))?.[1] ?? null;
}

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
  return ref?.startsWith(REF_PREFIX)
    ? ref.slice(REF_PREFIX.length) || null
    : null;
}

/** What is held and not yet billed on an order line: received, net of returns,
 * less what bills have taken. */
export function billableQty(
  line: Pick<PoLineRow, "net_received" | "billed_qty">,
): Dec {
  return positive(sub(qty(line.net_received), qty(line.billed_qty)));
}

/** The order lines a bill can still be raised for. */
export function billableLines(lines: readonly PoLineRow[]): PoLineRow[] {
  return lines.filter((line) => sign(billableQty(line)) > 0);
}

/** Orders a bill can be raised from or matched to: goods have arrived, and for a
 * match the currency is the bill's. */
const BILLABLE = new Set(["PARTIALLY_RECEIVED", "RECEIVED", "CLOSED"]);

export function billableOrders(
  orders: readonly PurchaseOrderRow[],
  currency?: string,
): PurchaseOrderRow[] {
  return orders.filter(
    (order) =>
      BILLABLE.has(order.lifecycle) &&
      (!currency || order.currency === currency),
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
    const poLineId =
      named && known.has(named) && !taken.has(named) ? named : null;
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

const NO_POLICY: Pick<
  MatchPolicy,
  "price_tolerance_pct" | "qty_tolerance_pct"
> = {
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
    const chosen = receiptLines.filter(
      (r) => r.po_line_id === orderLine.po_line_id,
    );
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
    sign(poPrice) > 0
      ? ratio(mul(absolute(priceDifference), HUNDRED), poPrice, 2)
      : null;
  const qtyPercent =
    sign(declared) > 0 ? ratio(mul(gap, HUNDRED), declared, 2) : ZERO;

  // Exact: variance% > tolerance%  <=>  |diff| * 100 > tolerance * basis.
  const priceTolerance = qty(policy.price_tolerance_pct);
  const qtyTolerance = qty(policy.qty_tolerance_pct);
  const priceOutside =
    sign(poPrice) > 0
      ? compare(
          mul(absolute(priceDifference), HUNDRED),
          mul(priceTolerance, poPrice),
        ) > 0
      : sign(priceDifference) !== 0;
  const qtyOutside =
    sign(declared) > 0 &&
    compare(mul(gap, HUNDRED), mul(qtyTolerance, declared)) > 0;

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
      problems.push(
        `"${orderLine.description}" is matched to more than one bill line.`,
      );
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
    if (preview.problem)
      problems.push(`${billLine.description}: ${preview.problem}`);
    else if (preview.priceOutside || preview.qtyOutside) willWait = true;
  }
  if (matched === 0)
    problems.push("Choose an order line for at least one line of the bill.");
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
              .map(([receipt_line_id, text]) => ({
                receipt_line_id,
                qty: text.trim(),
              }))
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

/** How a matched line differs from the order, in words. */
export function previewWords(
  preview: LinePreview,
  billLine: BillLine,
  orderLine: Pick<PoLineRow, "unit_price">,
  currency: string,
): { price: string; quantity: string } {
  const difference = formatQty(preview.priceDifference);
  const order = formatAmount(orderLine.unit_price, currency);
  const percent = preview.pricePercent
    ? ` (${percentText(preview.pricePercent)})`
    : "";
  const billed = formatQty(qty(billLine.quantity));
  return {
    price:
      difference === "0"
        ? `${order}, as ordered`
        : `${formatAmount(billLine.unit_price, currency)}, ordered at ${order}${percent}`,
    quantity:
      preview.excess.units > 0n
        ? `${billed} billed, ${formatQty(preview.funded)} taken from receipts (${percentText(preview.qtyPercent)} over)`
        : preview.shortfall.units === 0n
          ? `${billed}, all received`
          : `${billed} billed, ${formatQty(preview.funded)} received (${percentText(preview.qtyPercent)} short)`,
  };
}
