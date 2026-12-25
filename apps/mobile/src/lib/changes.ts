//! Changes to records that are already in the books: voiding or replacing an
//! issued invoice, reversing a receipt, and deciding and posting an expense
//! claim. The same operations and payloads as the web's `money-in/
//! invoice-changes` and `expenses/api`. Money stays the server's exact text.

import type { CallOptions, JsonRecord } from "@finops/api-client";

import { moneyOutReads } from "./money-out";
import { read, readPage, type Page } from "./items";
import { workspaceKeys } from "./query";
import { runSalesCommand } from "./sales";
import type { SortParams } from "@finops/api-client";

export interface InvoiceTarget {
  header_id: string;
  /** The `row_version` on screen: the server refuses a change to a newer one. */
  row_version: number;
  book_id: string | null;
}

export interface DatedReason {
  reason: string;
  accounting_date: string;
}

/** Reverses the journal entry; the invoice keeps its number. */
export const voidInvoice = (
  target: InvoiceTarget,
  input: DatedReason,
  key: string,
): Promise<JsonRecord> =>
  runSalesCommand(
    "commercial.document.void",
    {
      header_id: target.header_id,
      expected_version: target.row_version,
      reason: input.reason,
      accounting_date: input.accounting_date,
      book_id: target.book_id,
      approval_id: null,
    },
    key,
    target.book_id,
  );

/** Voids the invoice and opens a draft with the same lines; resolves to it. */
export async function replaceInvoice(
  target: InvoiceTarget,
  input: DatedReason,
  key: string,
): Promise<string | null> {
  const out = await runSalesCommand(
    "commercial.document.cancel_replace",
    {
      original_document_id: target.header_id,
      expected_original_version: target.row_version,
      void_reason: input.reason,
      accounting_date: input.accounting_date,
      book_id: target.book_id,
      approval_id: null,
    },
    key,
    target.book_id,
  );
  const id = out["replacement_header_id"];
  return typeof id === "string" ? id : null;
}

export interface PaymentRecord {
  payment_id: string;
  book_id: string | null;
  /** RECORDED or REVERSED. */
  lifecycle: string;
}

/** The payment behind a recorded receipt; null when the settlement has none. */
export async function paymentOfSettlement(
  settlementId: string,
  options: CallOptions = {},
): Promise<PaymentRecord | null> {
  const row = await read<Partial<PaymentRecord> | null>(
    "settlements/get_payment_by_settlement",
    { settlement_id: settlementId },
    options,
  );
  return row?.payment_id
    ? {
        payment_id: row.payment_id,
        book_id: row.book_id ?? null,
        lifecycle: row.lifecycle ?? "RECORDED",
      }
    : null;
}

/** Books the compensating entry; what it paid becomes owed again. */
export const reversePayment = (
  payment: PaymentRecord,
  input: { reason: string | null; accounting_date: string },
  key: string,
): Promise<JsonRecord> =>
  runSalesCommand(
    "corrections.payment.reverse",
    {
      payment_id: payment.payment_id,
      book_id: payment.book_id,
      accounting_date: input.accounting_date,
      reason: input.reason,
    },
    key,
    payment.book_id,
  );

// ---------------------------------------------------------------------------
// expense claims
// ---------------------------------------------------------------------------

export interface ClaimRow {
  claim_id: string;
  employee_name: string | null;
  claim_reference: string;
  report_date: string;
  currency: string;
  lifecycle: string;
  personal_total: string;
  card_total: string;
  line_count: number;
}

export const claimKeys = {
  all: (tenant: string) =>
    [...workspaceKeys.tenant(tenant), "money-out"] as const,
  list: (tenant: string, lifecycle: string) =>
    [...claimKeys.all(tenant), "claims", lifecycle] as const,
};

export const CLAIM_WORDS: Record<string, string> = {
  DRAFT: "Draft",
  SUBMITTED: "Submitted",
  APPROVED: "Approved",
  REJECTED: "Rejected",
  POSTED: "Posted",
  VOIDED: "Voided",
  CANCELLED: "Cancelled",
  DUPLICATE: "Duplicate",
};

/** A page at a time, newest first unless another order is asked for. */
export const listClaims = (
  filter: { lifecycle?: string; cursor?: string | null } & SortParams,
  options: CallOptions = {},
): Promise<Page<ClaimRow>> =>
  readPage<ClaimRow>(
    "expenses/list_claims",
    {
      lifecycle: filter.lifecycle,
      sort: filter.sort,
      direction: filter.direction,
      cursor: filter.cursor,
      limit: 50,
    },
    options,
  );

export type ClaimStep = "submit" | "approve" | "reject" | "post" | "cancel";

/** What may be done with a claim now. The server still decides. */
export function claimSteps(lifecycle: string): ClaimStep[] {
  switch (lifecycle) {
    case "DRAFT":
      return ["submit", "cancel"];
    case "SUBMITTED":
      return ["approve", "reject"];
    case "APPROVED":
      return ["post"];
    default:
      return [];
  }
}

export interface ClaimTarget {
  claim_id: string;
  book_id: string;
  report_date: string;
  planned_accounting_date: string | null;
  employee_header_id: string | null;
  card_header_id: string | null;
}

export async function runClaimStep(
  step: ClaimStep,
  claim: ClaimTarget,
  reason: string,
  key: string,
): Promise<void> {
  const claim_id = claim.claim_id;
  const send = (operation: string, payload: JsonRecord) =>
    runSalesCommand(operation, { claim_id, ...payload }, key, claim.book_id);
  const day = (iso: string) => iso.slice(0, 10);
  if (step === "submit")
    await send("expenses.claim.submit", {
      policy_set_name: "default",
      accounting_date: day(claim.report_date),
    });
  else if (step === "approve")
    await send("expenses.claim.decide", { decision: "APPROVE" });
  else if (step === "reject")
    await send("expenses.claim.decide", { decision: "REJECT", reason });
  else if (step === "cancel") await send("expenses.claim.cancel", { reason });
  else {
    // The version of the claim's own document, read just before posting.
    const headerId = claim.employee_header_id ?? claim.card_header_id;
    const header = headerId
      ? await moneyOutReads.getCommercialHeader(headerId)
      : null;
    const version = header?.["row_version"];
    if (typeof version !== "number")
      throw new Error("This claim has no document to post yet. Try again.");
    await send("expenses.claim.post", {
      book_id: claim.book_id,
      accounting_date: day(claim.planned_accounting_date ?? claim.report_date),
      expected_version: version,
    });
  }
}
