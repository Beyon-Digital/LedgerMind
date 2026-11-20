//! Typed calls for purchase orders (inventory spec S3): the order and receipt
//! reads and the order commands. Like the rest of the suite client, each
//! command sends the flat payload the server decodes, and money and quantities
//! stay exact decimal text end to end.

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

export type PoLifecycle =
  | "DRAFT"
  | "SUBMITTED"
  | "APPROVED"
  | "REJECTED"
  | "PARTIALLY_RECEIVED"
  | "RECEIVED"
  | "CLOSED"
  | "CANCELLED";

export type BillingState = "NONE" | "PARTIAL" | "FULL";

/** One row of `procurement/list_pos`. */
export interface PurchaseOrderRow {
  po_id: string;
  po_ref: string | null;
  party_id: string;
  /** `null` only when the order names a party this workspace cannot see. */
  vendor_name: string | null;
  currency: string;
  /** Exact money text with four decimals, for example "239.4568". */
  committed_total: string;
  lifecycle: PoLifecycle;
  billing_state: BillingState;
  approval_id: string | null;
  book_id: string | null;
  line_count: number;
  /** Lines that have arrived (net of returns) with nothing left to wait for. */
  lines_received: number;
  /** Lines whose billed quantity covers what is held. */
  lines_billed: number;
  row_version: number;
  created_at: string;
}

/** One row of `procurement/list_po_lines`: exact quantities (no trailing
 * zeros), money to four places. */
export interface PoLineRow {
  po_line_id: string;
  seq: number;
  line_kind: "GOODS" | "SERVICE";
  description: string;
  catalog_item_id: string | null;
  item_sku: string | null;
  item_name: string | null;
  stock_linked: boolean;
  uom_code: string | null;
  ordered_qty: string;
  unit_price: string;
  extended_amount: string;
  received_qty: string;
  returned_qty: string;
  net_received: string;
  outstanding: string;
  billed_qty: string;
  billed_value: string;
  cancelled_qty: string;
  over_tolerance_pct: string;
  account_id: string | null;
  account_number: string | null;
  account_name: string | null;
}

/** One row of `procurement/list_receipts`. */
export interface ReceiptRow {
  receipt_id: string;
  po_id: string;
  po_ref: string | null;
  party_id: string;
  vendor_name: string | null;
  doc_kind: "RECEIPT" | "RETURN";
  receipt_ref: string;
  /** A calendar date, `YYYY-MM-DD`. */
  doc_date: string;
  lifecycle: "POSTED" | "PENDING_TOLERANCE" | "REJECTED";
  line_count: number;
  goods_line_count: number;
  total_value: string;
  currency: string;
  /** The receipt's stock lines have been put into stock. */
  stocked: boolean;
  created_at: string;
}

export interface PoEventRow {
  event_id: string;
  seq: number;
  kind: string;
  created_at: string;
}

export const purchaseKeys = {
  root: () => [...suiteKeys.root(), "purchases"] as const,
  orders: (filters: { lifecycle: string; vendorId: string }) =>
    [...purchaseKeys.root(), "orders", filters.lifecycle, filters.vendorId] as const,
  order: (poId: string) => [...purchaseKeys.root(), "order", poId] as const,
  lines: (poId: string) => [...purchaseKeys.root(), "lines", poId] as const,
  receipts: (poId: string) => [...purchaseKeys.root(), "receipts", poId] as const,
  events: (poId: string) => [...purchaseKeys.root(), "events", poId] as const,
};

export function listPurchaseOrders(
  params: {
    lifecycle?: PoLifecycle;
    party_id?: string;
    po_id?: string;
    q?: string;
    limit?: number;
    cursor?: string;
  } = {},
  options: CallOptions = {},
): Promise<Page<PurchaseOrderRow>> {
  return readPage<PurchaseOrderRow>("procurement", "list_pos", params, options);
}

/** The header of one order, with its vendor's name and progress, or `null`. */
export async function getPurchaseOrder(
  poId: string,
  options: CallOptions = {},
): Promise<PurchaseOrderRow | null> {
  const page = await listPurchaseOrders({ po_id: poId, limit: 1 }, options);
  return page.items[0] ?? null;
}

export async function listPoLines(poId: string, options: CallOptions = {}): Promise<PoLineRow[]> {
  const page = await readPage<PoLineRow>(
    "procurement",
    "list_po_lines",
    { po_id: poId, limit: 200 },
    options,
  );
  return page.items;
}

export async function listPoReceipts(
  poId: string,
  options: CallOptions = {},
): Promise<ReceiptRow[]> {
  const page = await readPage<ReceiptRow>(
    "procurement",
    "list_receipts",
    { po_id: poId, limit: 200 },
    options,
  );
  return page.items;
}

/** The order's lifecycle journal, oldest first, from the generated `get_po`. */
export async function listPoEvents(poId: string, options: CallOptions = {}): Promise<PoEventRow[]> {
  const detail = await read<{ events?: PoEventRow[] }>(
    "procurement",
    "get_po",
    { po_id: poId },
    options,
  );
  return detail.events ?? [];
}

/** An order command. When it could not be delivered or answered and its
 * recorded outcome could not be read either (a lost connection or a server
 * error), whether it was recorded is not known, which is not a refusal: the
 * caller keeps its idempotency key so that submitting again cannot record it
 * twice. A refusal the server recorded, or a request it rejected, is final. */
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

export interface PoLineInput {
  line_kind: "GOODS" | "SERVICE";
  description: string;
  catalog_item_id: string | null;
  uom_code: string | null;
  /** Exact decimal text, up to eight places. */
  ordered_qty: string;
  /** Exact money text, up to four places. */
  unit_price: string;
  /** Over-receipt tolerance in percent, up to four places. */
  over_tolerance_pct: string;
  /** Required for a line that is not tracked in stock. */
  account_id: string | null;
}

export interface PurchaseOrderInput {
  book_id: string;
  party_id: string;
  currency: string;
  po_ref: string | null;
  lines: PoLineInput[];
}

/** `procurement.po.create`: a draft order. The same attempt key returns the
 * order that already exists, so a retry converges. */
export async function createPurchaseOrder(
  input: PurchaseOrderInput,
  attemptKey: string,
): Promise<{ po_id: string }> {
  const out = await run(
    "procurement.po.create",
    {
      book_id: input.book_id,
      party_id: input.party_id,
      budget_id: null,
      currency: input.currency,
      po_ref: input.po_ref,
      lines: input.lines.map((line) => ({
        requisition_line_id: null,
        dimension_set_id: null,
        ...line,
      })),
    },
    attemptKey,
    input.book_id,
  );
  const po = (out.po ?? {}) as Record<string, unknown>;
  return { po_id: String(po.po_id ?? "") };
}

/** `procurement.po.submit`: asks for approval. A rejected order can be
 * submitted again. */
export async function submitPurchaseOrder(poId: string, attemptKey: string): Promise<void> {
  await run("procurement.po.submit", { po_id: poId }, attemptKey);
}

/** `procurement.po.cancel` with no lines: cancels everything still to arrive. */
export async function cancelPurchaseOrder(poId: string, attemptKey: string): Promise<void> {
  await run("procurement.po.cancel", { po_id: poId, lines: [], reason: null }, attemptKey);
}

/** `procurement.po.decide`: an approver's answer to a submitted order. */
export async function decidePurchaseOrder(
  input: { po_id: string; decision: "APPROVE" | "REJECT"; reason: string | null },
  attemptKey: string,
): Promise<void> {
  await run("procurement.po.decide", { ...input }, attemptKey);
}
