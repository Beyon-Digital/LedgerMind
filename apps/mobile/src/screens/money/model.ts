//! Pure helpers for the money-in lane — status badges, form validation,
//! invoice state derivation. No React, no money arithmetic (amounts stay
//! Monetary_String and are only compared/validated for input, never summed).

import { businessToday } from "@finops/api-client";
import type { DocumentHeader, DocumentLine, OpenItem } from "./api";

export type BadgeTone =
  | "accent"
  | "neutral"
  | "success"
  | "warning"
  | "danger"
  | "info";

export interface StatusBadge {
  label: string;
  tone: BadgeTone;
}

// ---------------------------------------------------------------------------
// Document + open-item status badges (verbatim wire values → display labels)
// ---------------------------------------------------------------------------

const DOC_STATUS: Record<string, StatusBadge> = {
  DRAFT: { label: "Draft", tone: "neutral" },
  ISSUED: { label: "Issued", tone: "accent" },
  VOIDED: { label: "Voided", tone: "danger" },
  FULFILLED: { label: "Fulfilled", tone: "success" },
  PENDING: { label: "Pending", tone: "info" },
};

export function documentStatusBadge(
  header: Pick<DocumentHeader, "status">,
): StatusBadge {
  return DOC_STATUS[header.status] ?? { label: header.status, tone: "neutral" };
}

const ITEM_LIFECYCLE: Record<string, StatusBadge> = {
  OPEN: { label: "Open", tone: "accent" },
  SETTLED: { label: "Paid", tone: "success" },
  WRITTEN_OFF: { label: "Written off", tone: "danger" },
  CLOSED: { label: "Closed", tone: "neutral" },
};

const DISPUTE_LABEL: Record<string, string> = {
  DISPUTED: "Disputed",
  RESOLVED: "Dispute resolved",
};

/** Badge for an open item — SETTLED wins over OPEN; an OPEN item with
 * allocated money shows "Part paid"; a live dispute shows "Disputed". */
export function openItemBadge(
  item: Pick<
    OpenItem,
    "lifecycle" | "dispute_state" | "allocated_total" | "open_amount"
  >,
): StatusBadge {
  if (item.dispute_state !== "NONE" && DISPUTE_LABEL[item.dispute_state]) {
    return {
      label: DISPUTE_LABEL[item.dispute_state] ?? "Disputed",
      tone: "warning",
    };
  }
  if (item.lifecycle === "OPEN" && isPartPaid(item)) {
    return { label: "Part paid", tone: "warning" };
  }
  return (
    ITEM_LIFECYCLE[item.lifecycle] ?? { label: item.lifecycle, tone: "neutral" }
  );
}

/** An open item is part-paid when money was allocated but the item isn't
 * settled — detected via string comparison on Monetary_Strings
 * ("0.0000" < allocated < original), never client arithmetic. */
export function isPartPaid(
  item: Pick<OpenItem, "allocated_total" | "open_amount" | "lifecycle">,
): boolean {
  if (item.lifecycle !== "OPEN") return false;
  const allocated = item.allocated_total;
  const open = item.open_amount;
  if (!allocated || !open) return false;
  const allocatedPositive = !isZeroMoney(allocated);
  const openPositive = !isZeroMoney(open);
  return allocatedPositive && openPositive;
}

const ZERO_MONEY = /^-?0+(\.0+)?$/;
export function isZeroMoney(v: string | null | undefined): boolean {
  return v != null && ZERO_MONEY.test(v.trim());
}

// ---------------------------------------------------------------------------
// Display names + references
// ---------------------------------------------------------------------------

/** Invoice reference — issued docs show the document number, drafts show
 * their temporary ref. */
export function documentRef(
  header: Pick<DocumentHeader, "document_number" | "temporary_ref">,
): string {
  return header.document_number ?? header.temporary_ref;
}

/** What each kind of document is called and where its list is. Quotes and
 * credits share the invoice screens; only the words differ (as on the web). */
export interface DocumentWords {
  title: string;
  noun: string;
  list: string;
  party: "CUSTOMER" | "VENDOR";
}

const INVOICE_WORDS: DocumentWords = {
  title: "Invoice",
  noun: "invoice",
  list: "/money/incoming",
  party: "CUSTOMER",
};

const KIND_WORDS: Record<string, DocumentWords> = {
  QUOTE: {
    title: "Quote",
    noun: "quote",
    list: "/sales/quotes",
    party: "CUSTOMER",
  },
  CREDIT_NOTE: {
    title: "Credit note",
    noun: "credit note",
    list: "/sales/credit-notes",
    party: "CUSTOMER",
  },
  DEBIT_NOTE: {
    title: "Vendor credit",
    noun: "vendor credit",
    list: "/purchases/vendor-credits",
    party: "VENDOR",
  },
};

export function documentWords(kind: string | null | undefined): DocumentWords {
  return KIND_WORDS[kind ?? ""] ?? INVOICE_WORDS;
}

/** Today's date as an ISO calendar date for `accounting_date` / `issue_date`. */
export function todayIsoDate(now: Date = new Date()): string {
  return businessToday(now);
}

const ISO_DATE = /^\d{4}-\d{2}-\d{2}$/;
export function isIsoDate(v: string): boolean {
  return ISO_DATE.test(v.trim());
}

// ---------------------------------------------------------------------------
// Form validation — presence/shape only; no money math.
// ---------------------------------------------------------------------------

export interface InvoiceLineInput {
  description: string;
  quantity: string;
  unit_price: string;
}

/** Draft/create validation — every rule is a shape check the backend would
 * reject anyway; the message names the first failure. */
export function validateInvoiceInput(input: {
  party_id: string | null;
  currency: string;
  due_date: string;
  lines: InvoiceLineInput[];
}): string | null {
  if (!input.party_id) return "Choose a customer before saving.";
  if (!input.currency.trim()) return "A currency is required.";
  if (input.due_date.trim() && !isIsoDate(input.due_date)) {
    return "Due date must be YYYY-MM-DD.";
  }
  if (input.lines.length === 0) return "Add at least one line.";
  for (const line of input.lines) {
    if (!line.description.trim()) return "Every line needs a description.";
    if (!line.quantity.trim())
      return `Line "${line.description.trim()}" needs a quantity.`;
    if (!line.unit_price.trim()) {
      return `Line "${line.description.trim()}" needs a unit price.`;
    }
  }
  return null;
}

/** Receipt form validation — the allocation amount comes from the user and
 * must be a plain decimal string; the server enforces ≤ open_amount. */
export function validateReceiptInput(input: {
  open_item_id: string | null;
  amount: string;
  source_ref: string;
  funding_account_id: string | null;
  accounting_date: string;
}): string | null {
  if (!input.open_item_id) return "Choose the invoice this payment is for.";
  if (!input.amount.trim()) return "Enter the amount received.";
  if (!/^\d+(\.\d{1,4})?$/.test(input.amount.trim())) {
    return "Amount must be a positive decimal (up to 4 places).";
  }
  if (isZeroMoney(input.amount.trim()))
    return "Amount must be greater than zero.";
  if (!input.source_ref.trim()) {
    return "A receipt reference is required (e.g. the bank/reference number).";
  }
  if (!input.funding_account_id)
    return "Choose the account the money was received into.";
  if (!input.accounting_date.trim() || !isIsoDate(input.accounting_date)) {
    return "Receipt date must be YYYY-MM-DD.";
  }
  return null;
}

export function validateCustomerInput(input: { name: string }): string | null {
  if (!input.name.trim()) return "A customer name is required.";
  return null;
}

// ---------------------------------------------------------------------------
// Screen-state derivation (invoice detail) — the map's `invoice` and
// `invoice-part-paid` states are ONE surface keyed off the open item.
// ---------------------------------------------------------------------------

export type InvoiceScreenState =
  | "draft" // DRAFT header — editable, not yet issued
  | "issued-unpaid" // ISSUED, open item still fully open
  | "part-paid" // ISSUED, some money allocated
  | "paid" // open item SETTLED
  | "voided"
  | "other";

export function invoiceScreenState(
  header: Pick<DocumentHeader, "status"> | null | undefined,
  item:
    | Pick<OpenItem, "lifecycle" | "allocated_total" | "open_amount">
    | null
    | undefined,
): InvoiceScreenState {
  if (!header) return "other";
  if (header.status === "DRAFT") return "draft";
  if (header.status === "VOIDED") return "voided";
  if (header.status !== "ISSUED" && header.status !== "FULFILLED")
    return "other";
  if (!item) return "issued-unpaid"; // open item missing → treat as unpaid-ish read gap
  if (item.lifecycle === "SETTLED" || isZeroMoney(item.open_amount))
    return "paid";
  if (isPartPaid(item)) return "part-paid";
  return "issued-unpaid";
}

/** The "Total" line to show for a draft in review: header gross_total is the
 * authoritative number once present; while a draft keeps zero-total columns
 * we fall back to the sum-free display "—" (unavailable) rather than
 * computing. */
export function headerGrossOrNull(
  header: Pick<DocumentHeader, "gross_total">,
): string | null {
  return isZeroMoney(header.gross_total) ? null : header.gross_total;
}

/** A draft has "real" totals when the backend computed them (issue-time);
 * for the review screen this decides between a totals block and the
 * per-line stored columns + an explicit "calculated on issue" note. */
export function draftTotalsAvailable(
  header: Pick<DocumentHeader, "status" | "gross_total">,
): boolean {
  return header.status !== "DRAFT" || !isZeroMoney(header.gross_total);
}

/** Lines render their stored server-computed columns; a line with only the
 * raw inputs (extended==0) still shows quantity × unit price verbatim. */
export function lineGrossOrNet(
  line: Pick<DocumentLine, "gross_amount" | "net_amount" | "extended">,
): string {
  return line.gross_amount || line.net_amount || line.extended;
}
