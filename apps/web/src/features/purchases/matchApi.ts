//! Typed calls for bills against purchase orders (inventory spec S5): the
//! matches of a bill, the order's receipt lines a three-way match can use, the
//! tolerance policy, the goods received not invoiced (GRNI) tie-out, and the
//! two match commands. Like the rest of the suite client, each command sends the
//! flat payload the server decodes, and money and quantities stay exact decimal
//! text end to end.

import {
  ApiError,
  type CallOptions,
  type ExecutionResult,
  type JsonRecord,
} from "@finops/api-client";

import { OutcomeUnknownError } from "../inventory/errors";
import {
  command,
  failureMessage,
  read,
  readPage,
  resultOf,
  succeeded,
  suiteKeys,
  type Page,
} from "../suite/api";

export type MatchStatus = "PENDING_TOLERANCE" | "APPLIED" | "REJECTED";
export type MatchMode = "TWO_WAY" | "THREE_WAY";

/** One row of `procurement/list_matches`: a bill's match to purchase orders. */
export interface BillMatchRow {
  match_id: string;
  bill_id: string;
  status: MatchStatus;
  work_item_id: string | null;
  vendor_reference: string;
  vendor_name: string | null;
  currency: string;
  /** Exact money text with four decimals. */
  declared_total: string;
  bill_lifecycle: string;
  line_count: number;
  /** Lines whose variance fell outside the tolerance. */
  breach_count: number;
  /** The orders the bill was matched to. */
  po_ids: string[];
  decided_by_id: string | null;
  created_at: string;
  updated_at: string;
}

/** One row of `procurement/list_match_lines`. Quantities and percentages are
 * plain decimal text with no trailing zeros. */
export interface MatchLineRow {
  match_line_id: string;
  seq: number;
  mode: MatchMode;
  bill_line_id: string;
  bill_description: string | null;
  po_id: string;
  po_ref: string | null;
  po_line_id: string;
  po_line_seq: number;
  po_description: string;
  declared_qty: string;
  /** What receipts funded. */
  billed_qty: string;
  qty_variance: string;
  qty_variance_pct: string;
  po_unit_price: string;
  bill_unit_price: string;
  price_variance: string;
  price_variance_pct: string;
  po_basis_amount: string;
  bill_basis_amount: string;
  tolerance_state: "WITHIN" | "BREACH";
}

/** One row of `procurement/list_receipt_lines`: a posted receipt line that can
 * fund a bill, with what is left of it. */
export interface FundableReceiptLine {
  receipt_line_id: string;
  po_line_id: string;
  receipt_id: string;
  receipt_ref: string;
  doc_date: string;
  seq: number;
  kind: "GOODS_RECEIPT" | "SERVICE_ACCEPTANCE";
  quantity: string;
  consumed: string;
  free: string;
}

/** The tolerance a match is judged by. Percentages are plain decimal text. */
export interface MatchPolicy {
  price_tolerance_pct: string;
  qty_tolerance_pct: string;
  scope: "BOOK" | "ENTITY";
  revision: number;
}

/** The GRNI tie-out for a book: what was received, what bills took, and what
 * the ledger holds. Money is exact text with four decimals. */
export interface GrniTieOut {
  book_id: string;
  accrued_receipt_value: string;
  billed_po_basis: string;
  billed_bill_basis: string;
  unbilled_accrual: string;
  expected_grni_balance: string;
  gl_grni_balance: string;
  agrees: boolean;
}

/** A line of a bill, from the generated `commercial/list_lines`. */
export interface BillLine {
  line_id: string;
  ordinal: number;
  description: string;
  quantity: string;
  /** Money with four decimals. */
  unit_price: string;
  source_line_ref: string | null;
}

export const matchKeys = {
  root: () => [...suiteKeys.root(), "bill-matches"] as const,
  ofBill: (billId: string) => [...matchKeys.root(), "bill", billId] as const,
  ofOrder: (poId: string) => [...matchKeys.root(), "order", poId] as const,
  lines: (matchId: string) => [...matchKeys.root(), "lines", matchId] as const,
  vendorOrders: (partyId: string) => [...matchKeys.root(), "vendor-orders", partyId] as const,
  receiptLines: (poId: string) => [...matchKeys.root(), "receipt-lines", poId] as const,
  policy: (bookId: string | null) => [...matchKeys.root(), "policy", bookId] as const,
  tieOut: (bookId: string | null, account: string | null) =>
    [...matchKeys.root(), "tie-out", bookId, account] as const,
  billLines: (headerId: string) => [...matchKeys.root(), "bill-lines", headerId] as const,
};

export function listBillMatches(
  params: { bill_id?: string; po_id?: string; status?: MatchStatus; limit?: number } = {},
  options: CallOptions = {},
): Promise<Page<BillMatchRow>> {
  return readPage<BillMatchRow>("procurement", "list_matches", params, options);
}

export async function listMatchLines(
  matchId: string,
  options: CallOptions = {},
): Promise<MatchLineRow[]> {
  const page = await readPage<MatchLineRow>(
    "procurement",
    "list_match_lines",
    { match_id: matchId, limit: 200 },
    options,
  );
  return page.items;
}

export async function listFundableReceiptLines(
  poId: string,
  options: CallOptions = {},
): Promise<FundableReceiptLine[]> {
  const page = await readPage<FundableReceiptLine>(
    "procurement",
    "list_receipt_lines",
    { po_id: poId, limit: 200 },
    options,
  );
  return page.items;
}

/** The tolerance for a book, or `null` when none is set (then every variance
 * falls outside it). */
export async function getMatchPolicy(
  bookId: string,
  options: CallOptions = {},
): Promise<MatchPolicy | null> {
  const out = await read<{ policy: MatchPolicy | null }>(
    "procurement",
    "match_policy",
    { book_id: bookId },
    options,
    bookId,
  );
  return out.policy ?? null;
}

export function getGrniTieOut(
  bookId: string,
  grniAccountNumber: string,
  options: CallOptions = {},
): Promise<GrniTieOut> {
  return read<GrniTieOut>(
    "procurement",
    "match_tie_out",
    { book_id: bookId, grni_account_number: grniAccountNumber },
    options,
    bookId,
  );
}

/** The lines of a bill's commercial document, in order. */
export async function listBillLines(
  headerId: string,
  options: CallOptions = {},
): Promise<BillLine[]> {
  const page = await readPage<BillLine>(
    "commercial",
    "list_lines",
    { header_id: headerId },
    options,
  );
  return [...page.items].sort((a, b) => a.ordinal - b.ordinal);
}

/** A match command. When it could not be delivered or answered and its recorded
 * outcome could not be read either, whether it was recorded is not known, which
 * is not a refusal: the caller keeps its idempotency key so that submitting
 * again cannot record it twice. A refusal the server recorded, or a request it
 * rejected, is final. */
async function run(
  operation: string,
  payload: JsonRecord,
  key: string,
  bookId?: string | null,
): Promise<Record<string, unknown>> {
  let result: ExecutionResult;
  try {
    result = await command(operation, payload, key, {}, bookId);
  } catch (reason) {
    const rejected = reason instanceof ApiError && reason.status >= 400 && reason.status < 500;
    throw rejected ? reason : new OutcomeUnknownError(reason);
  }
  if (!succeeded(result)) throw new Error(failureMessage(result));
  return resultOf(result);
}

export type MatchLineInput = {
  bill_line_id: string;
  po_line_id: string;
  mode: MatchMode;
  /** Three-way only: the receipt lines and the exact quantity taken from each. */
  allocations: { receipt_line_id: string; qty: string }[];
};

/** What the server did with a match. */
export interface MatchResult {
  match_id: string;
  status: MatchStatus;
}

/** `procurement.match.apply`: binds the bill's lines to order lines and the
 * received quantity that funds them. Inside the tolerance it is applied; outside
 * it waits for an approver. */
export async function applyBillMatch(
  input: { bill_id: string; lines: MatchLineInput[] },
  attemptKey: string,
  bookId: string | null,
): Promise<MatchResult> {
  const out = await run("procurement.match.apply", { ...input }, attemptKey, bookId);
  return matchResult(out);
}

/** `procurement.match.decide`: an approver's answer to a match outside the
 * tolerance. */
export async function decideBillMatch(
  input: { match_id: string; decision: "APPROVE" | "REJECT"; reason: string | null },
  attemptKey: string,
): Promise<MatchResult> {
  const out = await run("procurement.match.decide", { ...input }, attemptKey);
  return matchResult(out);
}

function matchResult(out: Record<string, unknown>): MatchResult {
  const link = (out.match ?? {}) as Record<string, unknown>;
  return {
    match_id: String(link.match_id ?? ""),
    status: (link.status as MatchStatus | undefined) ?? "APPLIED",
  };
}
