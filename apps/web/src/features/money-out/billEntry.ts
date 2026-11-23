//! Manual bill entry — validation, wire payloads and the three commands behind
//! `BillNewPage`: draft the BILL document, register it as a payable bill, and
//! (from the vendor picker) create a vendor.
//!
//! Money and quantities are strings end to end. Nothing here parses them into a
//! number or does arithmetic; the server works out totals when it registers.
//!
//! Idempotency: one strategy, content-derived keys (`commandIdempotencyKey`), so
//! a retry after a lost response replays the same key and never creates a
//! second draft, bill or vendor. The `epoch` only moves after the server gave a
//! definite "no" (a recorded FAILED or DENIED receipt, where nothing was
//! written), so a retry after a real refusal is judged afresh instead of
//! replaying the refusal. A transport failure never moves it.

import type { ItemChoice } from "../suite/ItemPicker";
import {
  commandIdempotencyKey,
  financeV2Api,
  isMoneyString,
  scaledMoney,
  type CallOptions,
  type ExecutionResult,
  type JsonRecord,
} from "@finops/api-client";
import type { PickerItem } from "@finops/ui/primitives";

import {
  resultOf,
  searchAccounts,
  searchParties,
  type AccountOption,
  type PartySummary,
} from "../suite/api";
import { registerBill } from "./api";

// ---------------------------------------------------------------------------
// form values + validation
// ---------------------------------------------------------------------------

export interface BillLineValues {
  /** Local row identity (React key); never sent. */
  rowId: number;
  description: string;
  quantity: string;
  unitPrice: string;
  account: PickerItem | null;
  /** The catalog item the line was picked from, if any. */
  catalogItem?: ItemChoice | null;
  /** A line raised from a purchase order carries the order line it bills
   * (`po-line:<id>`), and the item and unit of that order line. */
  sourceLineRef?: string | null;
  catalogItemId?: string | null;
  uomCode?: string | null;
}

export interface BillFormValues {
  vendor: PickerItem | null;
  vendorReference: string;
  invoiceDate: string;
  dueDate: string;
  currency: string | null;
  memo: string;
  lines: BillLineValues[];
}

export interface LineErrors {
  description?: string;
  quantity?: string;
  unitPrice?: string;
}

export interface BillErrors {
  vendor?: string;
  vendorReference?: string;
  invoiceDate?: string;
  dueDate?: string;
  currency?: string;
  lines: Record<number, LineErrors>;
  /** At least one line is needed. */
  noLines?: string;
}

export const MAX_REFERENCE_LENGTH = 127;
const DATE_SHAPE = /^\d{4}-\d{2}-\d{2}$/;

/** A real calendar date in YYYY-MM-DD (rejects 2026-02-31). */
export function isCalendarDate(value: string): boolean {
  if (!DATE_SHAPE.test(value)) return false;
  const parsed = new Date(`${value}T00:00:00Z`);
  return !Number.isNaN(parsed.getTime()) && parsed.toISOString().slice(0, 10) === value;
}

/** Quantities and prices: a plain positive decimal with at most four places. */
export function positiveDecimalError(raw: string, what: string): string | null {
  const value = raw.trim();
  if (!value) return `Enter the ${what}.`;
  if (!isMoneyString(value) || value.startsWith("-")) {
    return `Use digits and a decimal point only for the ${what}.`;
  }
  const fraction = value.split(".")[1] ?? "";
  if (fraction.length > 4) return `Use at most 4 decimal places for the ${what}.`;
  if (scaledMoney(value) === 0n) return `The ${what} must be more than zero.`;
  return null;
}

export function validateBill(values: BillFormValues): BillErrors {
  const errors: BillErrors = { lines: {} };
  if (!values.vendor) errors.vendor = "Choose the vendor this bill is from.";
  const reference = values.vendorReference.trim();
  if (!reference) errors.vendorReference = "Enter the vendor's invoice number.";
  else if (reference.length > MAX_REFERENCE_LENGTH) {
    errors.vendorReference = `Use ${MAX_REFERENCE_LENGTH} characters or fewer.`;
  }
  if (!values.invoiceDate) errors.invoiceDate = "Enter the invoice date.";
  else if (!isCalendarDate(values.invoiceDate)) errors.invoiceDate = "Enter a valid date.";
  if (values.dueDate) {
    if (!isCalendarDate(values.dueDate)) errors.dueDate = "Enter a valid date.";
    else if (isCalendarDate(values.invoiceDate) && values.dueDate < values.invoiceDate) {
      errors.dueDate = "The due date can't be before the invoice date.";
    }
  }
  if (!values.currency) errors.currency = "Choose a currency.";
  if (values.lines.length === 0) errors.noLines = "Add at least one line.";
  values.lines.forEach((line, index) => {
    const lineErrors: LineErrors = {};
    if (!line.description.trim()) lineErrors.description = "Describe what was billed.";
    const quantity = positiveDecimalError(line.quantity, "quantity");
    if (quantity) lineErrors.quantity = quantity;
    const price = positiveDecimalError(line.unitPrice, "unit price");
    if (price) lineErrors.unitPrice = price;
    if (Object.keys(lineErrors).length > 0) errors.lines[index] = lineErrors;
  });
  return errors;
}

export function hasErrors(errors: BillErrors): boolean {
  return (
    Boolean(
      errors.vendor ||
        errors.vendorReference ||
        errors.invoiceDate ||
        errors.dueDate ||
        errors.currency ||
        errors.noLines,
    ) || Object.keys(errors.lines).length > 0
  );
}

// ---------------------------------------------------------------------------
// pickers (names for people, never identifiers)
// ---------------------------------------------------------------------------

export async function searchVendors(query: string, options: CallOptions = {}) {
  const page = await searchParties({ role: "VENDOR", q: query || undefined, limit: 25 }, options);
  return page.items.map(vendorOption);
}

export function vendorOption(party: PartySummary): PickerItem {
  return { id: party.party_id, label: party.display_name, detail: party.email ?? undefined };
}

export async function searchExpenseAccounts(
  query: string,
  bookId: string | null,
  options: CallOptions = {},
): Promise<PickerItem[]> {
  const page = await searchAccounts(
    { q: query || undefined, account_type: "EXPENSE", limit: 25 },
    options,
    bookId,
  );
  return page.items.filter((a) => a.is_active).map(accountOption);
}

export function accountOption(account: AccountOption): PickerItem {
  return { id: account.id, label: account.account_name, detail: account.account_number };
}

// ---------------------------------------------------------------------------
// commands
// ---------------------------------------------------------------------------

function draftPayload(values: BillFormValues, bookId: string): JsonRecord {
  const reference = values.vendorReference.trim();
  return {
    kind: "BILL",
    party_id: values.vendor?.id ?? "",
    book_id: bookId,
    series_id: null,
    currency: values.currency ?? "",
    payment_terms_id: null,
    due_date: values.dueDate || null,
    original_header_id: null,
    independent_credit_reason: null,
    doc_discount_percent: null,
    doc_discount_amount: null,
    memo: values.memo.trim() || `Vendor bill ${reference}`,
    source_channel: "WEB",
    lines: values.lines.map((line) => ({
      catalog_item_id: line.catalogItem?.item.catalog_item_id ?? line.catalogItemId ?? null,
      description: line.description.trim(),
      quantity: line.quantity.trim(),
      unit_price: line.unitPrice.trim(),
      uom_code: line.catalogItem?.item.uom_code ?? line.uomCode ?? null,
      discount_percent: null,
      tax_code: null,
      tax_mode: null,
      account_id: line.account?.id ?? null,
      dimension_set_id: null,
      source_line_ref: line.sourceLineRef ?? null,
    })),
  };
}

/** `commercial.document.draft` with `kind: "BILL"`. The key also covers the
 * vendor reference and invoice date, so two bills with identical lines but a
 * different invoice number are two drafts. */
export function draftManualBill(
  values: BillFormValues,
  bookId: string,
  epoch: number,
  options: CallOptions = {},
): Promise<ExecutionResult> {
  const payload = draftPayload(values, bookId);
  const key = commandIdempotencyKey("bill.manual.draft", {
    payload,
    vendor_reference: values.vendorReference.trim(),
    vendor_invoice_date: values.invoiceDate,
    epoch,
  });
  return financeV2Api.commandWithRecovery("commercial.document.draft", payload, key, {
    ...options,
    headers: { "x-book-id": bookId, ...options.headers },
  });
}

/** `payables.bill.register` over a saved draft. Only this step runs on a retry
 * once the draft exists. */
export function registerManualBill(
  input: {
    headerId: string;
    vendorReference: string;
    invoiceDate: string;
    beneficiaryId: string | null;
  },
  epoch: number,
  options: CallOptions = {},
): Promise<ExecutionResult> {
  const vendorReference = input.vendorReference.trim();
  return registerBill(
    {
      header_id: input.headerId,
      vendor_reference: vendorReference,
      vendor_invoice_date: input.invoiceDate,
      beneficiary_id: input.beneficiaryId,
    },
    commandIdempotencyKey("bill.manual.register", {
      header_id: input.headerId,
      vendor_reference: vendorReference,
      vendor_invoice_date: input.invoiceDate,
      beneficiary_id: input.beneficiaryId,
      epoch,
    }),
    options,
  );
}

/** `commercial.party.create` with the VENDOR role. Mirrors the customer one. */
export function createVendorParty(
  input: { displayName: string; email: string },
  epoch: number,
  options: CallOptions = {},
): Promise<ExecutionResult> {
  const email = input.email.trim();
  const payload: JsonRecord = {
    display_name: input.displayName.trim(),
    party_kind: "ORGANIZATION",
    external_ref: null,
    notes: "",
    roles: ["VENDOR"],
    addresses: [],
    channels: email
      ? [
          {
            channel_key: "primary-email",
            channel: "EMAIL",
            channel_value: email,
            is_primary: true,
          },
        ]
      : [],
    tax_identities: [],
  };
  const key = commandIdempotencyKey("bill.manual.vendor", { payload, epoch });
  return financeV2Api.commandWithRecovery("commercial.party.create", payload, key, options);
}

// ---------------------------------------------------------------------------
// reading results
// ---------------------------------------------------------------------------

export function draftHeaderId(result: ExecutionResult): string | null {
  const id = resultOf(result).header_id;
  return typeof id === "string" && id ? id : null;
}

export type RegisterOutcome =
  /** A bill exists and is ready for review. */
  | { kind: "registered"; billId: string }
  /** The server flagged it as a likely duplicate; the duplicate page decides. */
  | { kind: "suspect"; billId: string }
  /** The same vendor reference and amount were already on file. */
  | { kind: "already"; billId: string }
  /** Same vendor reference, different amount or date: parked, no bill created. */
  | { kind: "conflict"; existingBillId: string | null }
  /** The receipt succeeded but named no bill. */
  | { kind: "unknown" };

export function readRegisterOutcome(result: ExecutionResult): RegisterOutcome {
  const payload = resultOf(result);
  const bill =
    payload.bill && typeof payload.bill === "object" && !Array.isArray(payload.bill)
      ? (payload.bill as Record<string, unknown>)
      : null;
  const billId = typeof bill?.bill_id === "string" ? bill.bill_id : null;
  const duplicateOf =
    typeof payload.duplicate_of_bill_id === "string" ? payload.duplicate_of_bill_id : null;
  if (payload.duplicate_conflict === true) return { kind: "conflict", existingBillId: duplicateOf };
  if (!billId) return { kind: "unknown" };
  if (payload.suspect_of_bill_id || bill?.duplicate_state === "SUSPECT") {
    return { kind: "suspect", billId };
  }
  if (payload.created === false && duplicateOf) return { kind: "already", billId };
  return { kind: "registered", billId };
}
