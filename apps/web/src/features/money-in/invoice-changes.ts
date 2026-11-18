//! Changing an issued invoice or a recorded receipt: void, credit note,
//! cancel and replace, receipt reversal, plus the exact draft-totals preview.
//!
//! Same conventions as `./api.ts` and `../suite/api.ts`: flat UPPER_SNAKE
//! payloads, money as text end to end (never parsed, never summed here), and
//! success only when the command receipt says SUCCEEDED. A command can answer
//! HTTP 200 and still be DENIED, and a 4xx arrives as a thrown `ApiError`, so
//! both paths land in `changeFailureMessage`.

import {
  ApiError,
  financeV2Api,
  requestJson,
  unwrapV2Read,
  type CallOptions,
  type ExecutionResult,
  type JsonRecord,
  type JsonValue,
} from "@finops/api-client";

import { newAttemptKey } from "../suite/api";
import { receiptSucceeded } from "./api";

// ---------------------------------------------------------------------------
// plumbing
// ---------------------------------------------------------------------------

function scopeHeaders(bookId: string | null | undefined, options: CallOptions): CallOptions {
  if (!bookId) return options;
  return { ...options, headers: { "x-book-id": bookId, ...options.headers } };
}

function resultField(result: ExecutionResult, key: string): string | null {
  const value = result.receipt?.result;
  if (value && typeof value === "object" && !Array.isArray(value)) {
    const field = (value as JsonRecord)[key];
    if (typeof field === "string") return field;
  }
  return null;
}

/** One user click is one attempt: a fresh key per click, reused by
 * `commandWithRecovery` for its own transport retries only. A person who
 * fixes the date or reason and tries again is a different attempt. */
async function run(
  operation: string,
  prefix: string,
  payload: JsonRecord,
  bookId: string | null,
  options: CallOptions,
): Promise<ExecutionResult> {
  return financeV2Api.commandWithRecovery(
    operation,
    payload,
    newAttemptKey(prefix),
    scopeHeaders(bookId, options),
  );
}

// ---------------------------------------------------------------------------
// failure wording
// ---------------------------------------------------------------------------

const CODE_MESSAGES: Record<string, string> = {
  APPROVAL_REQUIRED: "This invoice needs an approval first.",
  APPROVAL_STALE: "The approval for this invoice is out of date. Ask for a new one.",
  PERIOD_CLOSED: "That period is closed. Reopen it in Close, or pick a later date.",
  VERSION_CONFLICT: "This invoice changed. Reload and try again.",
  FORBIDDEN: "You don't have permission to change this invoice.",
};

/** Plain words for a failed change. Accepts the receipt's `error_code` or an
 * `ApiError.code`; falls back to the server's reason, then a safe default. */
export function changeFailureMessage(
  code: string | null | undefined,
  reason?: string | null,
  fallback = "That change did not go through. Nothing was recorded, so it is safe to try again.",
): string {
  if (code && CODE_MESSAGES[code]) return CODE_MESSAGES[code];
  if (reason && CODE_MESSAGES[reason]) return CODE_MESSAGES[reason];
  return reason || fallback;
}

/** The inline message for a thrown error (4xx/5xx) from a change command. */
export function changeErrorMessage(error: unknown): string {
  if (error instanceof ApiError) {
    return changeFailureMessage(
      error.code,
      error.status === 409 ? "VERSION_CONFLICT" : null,
      error.message,
    );
  }
  return error instanceof Error ? error.message : changeFailureMessage(null);
}

/** A change that did not go through, with the server's code when there is one. */
export class ChangeError extends Error {
  constructor(
    message: string,
    readonly code: string | null = null,
  ) {
    super(message);
    this.name = "ChangeError";
  }
}

/** True when the failure is the lost-update gate: the invoice moved on. */
export function isVersionConflict(error: unknown): boolean {
  if (error instanceof ChangeError) return error.code === "VERSION_CONFLICT";
  return error instanceof ApiError && (error.code === "VERSION_CONFLICT" || error.status === 409);
}

/** Returns the result when the receipt SUCCEEDED, otherwise throws an Error
 * whose message is the plain-words failure. Nothing but SUCCEEDED counts. */
export function requireSucceeded(result: ExecutionResult): ExecutionResult {
  if (receiptSucceeded(result)) return result;
  throw new ChangeError(
    changeFailureMessage(result.receipt?.error_code, result.receipt?.error_reason),
    result.receipt?.error_code ?? null,
  );
}

// ---------------------------------------------------------------------------
// invoice commands
// ---------------------------------------------------------------------------

export interface InvoiceTarget {
  header_id: string;
  /** The `row_version` the person is looking at (lost-update gate). */
  row_version: number;
  book_id: string | null;
}

/** `commercial.document.void` — reverses the journal entry, keeps the number. */
export async function voidInvoice(
  target: InvoiceTarget,
  input: { reason: string; accounting_date: string },
  options: CallOptions = {},
): Promise<{ void_journal_id: string | null }> {
  const payload: JsonRecord = {
    header_id: target.header_id,
    expected_version: target.row_version,
    reason: input.reason,
    accounting_date: input.accounting_date,
    book_id: target.book_id,
    approval_id: null,
  };
  const result = requireSucceeded(
    await run("commercial.document.void", "invoice-void", payload, target.book_id, options),
  );
  return { void_journal_id: resultField(result, "void_journal_id") };
}

/** `commercial.document.correct` — issues a credit note in one command.
 * Leaving `lines` out makes the server mirror the original's stored lines
 * exactly (a full credit), so no line or amount is rebuilt in the browser. */
export async function creditInvoice(
  target: InvoiceTarget,
  input: { reason: string; accounting_date: string },
  options: CallOptions = {},
): Promise<{ correction_header_id: string | null; document_number: string | null }> {
  const payload: JsonRecord = {
    original_header_id: target.header_id,
    expected_original_version: target.row_version,
    reason: input.reason,
    accounting_date: input.accounting_date,
    correction_kind: "CREDIT_NOTE",
    book_id: target.book_id,
    memo: input.reason,
    source_channel: "WEB",
    approval_id: null,
  };
  const result = requireSucceeded(
    await run("commercial.document.correct", "invoice-credit", payload, target.book_id, options),
  );
  return {
    correction_header_id: resultField(result, "correction_header_id"),
    document_number: resultField(result, "document_number"),
  };
}

/** `commercial.document.cancel_replace` — voids the original and opens its
 * replacement with the same lines. */
export async function cancelAndReplaceInvoice(
  target: InvoiceTarget,
  input: { reason: string; accounting_date: string },
  options: CallOptions = {},
): Promise<{ replacement_header_id: string | null }> {
  const payload: JsonRecord = {
    original_document_id: target.header_id,
    expected_original_version: target.row_version,
    void_reason: input.reason,
    accounting_date: input.accounting_date,
    book_id: target.book_id,
    approval_id: null,
  };
  const result = requireSucceeded(
    await run(
      "commercial.document.cancel_replace",
      "invoice-replace",
      payload,
      target.book_id,
      options,
    ),
  );
  return { replacement_header_id: resultField(result, "replacement_header_id") };
}

// ---------------------------------------------------------------------------
// receipt reversal
// ---------------------------------------------------------------------------

export interface PaymentRecord {
  payment_id: string;
  book_id: string | null;
  /** RECORDED | REVERSED */
  lifecycle: string;
}

/** `settlements/get_payment_by_settlement` — the payment record behind a
 * recorded receipt (null when the settlement has none). */
export async function getPaymentBySettlement(
  settlementId: string,
  options: CallOptions = {},
): Promise<PaymentRecord | null> {
  const params = new URLSearchParams({ settlement_id: settlementId });
  const row = unwrapV2Read<Partial<PaymentRecord> | null>(
    await requestJson<JsonValue>(
      `/api/v2/finance/reads/settlements/get_payment_by_settlement?${params.toString()}`,
      {},
      options,
    ),
  );
  if (!row?.payment_id) return null;
  return {
    payment_id: row.payment_id,
    book_id: row.book_id ?? null,
    lifecycle: row.lifecycle ?? "RECORDED",
  };
}

/** `corrections.payment.reverse` — books the compensating entry. */
export async function reverseReceipt(
  input: {
    payment_id: string;
    book_id: string;
    accounting_date: string;
    reason: string | null;
  },
  options: CallOptions = {},
): Promise<void> {
  const payload: JsonRecord = {
    payment_id: input.payment_id,
    book_id: input.book_id,
    accounting_date: input.accounting_date,
    reason: input.reason,
  };
  requireSucceeded(
    await run("corrections.payment.reverse", "receipt-reverse", payload, input.book_id, options),
  );
}

// ---------------------------------------------------------------------------
// draft totals preview
// ---------------------------------------------------------------------------

export interface PreviewComponent {
  name: string;
  rate: string | null;
  tax_amount: string;
}

export interface PreviewLine {
  line_key: string;
  extended: string;
  line_discount: string;
  tax_base: string;
  net: string;
  tax: string;
  gross: string;
  tax_code: string | null;
  components: PreviewComponent[];
}

/** `commercial/preview_totals` — exact calculator output for a draft's lines:
 * what issuing would freeze. All money is text; never add it up client side. */
export interface TotalsPreview {
  header_id?: string;
  lines: PreviewLine[];
  extended_total: string;
  discount_total: string;
  net_total: string;
  tax_total: string;
  gross_total: string;
}

export async function previewTotals(
  headerId: string,
  options: CallOptions = {},
): Promise<TotalsPreview> {
  const params = new URLSearchParams({ header_id: headerId });
  const preview = unwrapV2Read<TotalsPreview>(
    await requestJson<JsonValue>(
      `/api/v2/finance/reads/commercial/preview_totals?${params.toString()}`,
      {},
      options,
    ),
  );
  return { ...preview, lines: preview.lines ?? [] };
}

/** Tax by component across a preview's lines, grouped by name and rate, each
 * group showing the server's per-line amounts in order. No sums: when a
 * component appears on several lines the lines are listed separately. */
export function previewComponentRows(
  preview: TotalsPreview,
): { key: string; line_key: string; name: string; rate: string | null; tax_amount: string }[] {
  const rows: {
    key: string;
    line_key: string;
    name: string;
    rate: string | null;
    tax_amount: string;
  }[] = [];
  preview.lines.forEach((line, lineIndex) => {
    line.components.forEach((component, componentIndex) => {
      rows.push({
        key: `${line.line_key}-${lineIndex}-${componentIndex}`,
        line_key: line.line_key,
        name: component.name,
        rate: component.rate,
        tax_amount: component.tax_amount,
      });
    });
  });
  return rows;
}
