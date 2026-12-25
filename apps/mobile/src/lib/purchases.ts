//! Purchases on the phone: manual bill entry, payments made and vendor credits.
//! The rules mirror web (`features/money-out/billEntry.ts`, `billApprove.ts`,
//! `features/lists/api.ts`). Money and quantities are exact text end to end.

import {
  commandIdempotencyKey,
  financeV2Api,
  isMoneyString,
  requestJson,
  scaledMoney,
  unwrapV2Read,
  type CallOptions,
  type ExecutionResult,
  type JsonRecord,
  type JsonValue,
  type PayeeDetailsStored,
  type SortParams,
} from "@finops/api-client";

import { answered } from "./attempt-key";
import {
  decideBill,
  moneyOutReads,
  postBill,
  registerBill,
  submitBill,
} from "./money-out";
import { workspaceKeys } from "./query";
import {
  CommandRefused,
  type DisplayStatus,
  type Page,
  type StatusDocument,
  type StatusTotal,
} from "./standard";

// ---------------------------------------------------------------------------
// plumbing
// ---------------------------------------------------------------------------

type Params = Record<string, string | number | null | undefined>;

export async function readData<T>(
  path: string,
  params: Params = {},
  options: CallOptions = {},
  bookId?: string | null,
): Promise<T> {
  const qs = new URLSearchParams();
  for (const [key, value] of Object.entries(params)) {
    if (value !== null && value !== undefined && value !== "")
      qs.set(key, String(value));
  }
  const suffix = qs.toString() ? `?${qs.toString()}` : "";
  return unwrapV2Read<T>(
    await requestJson<JsonValue>(
      `/api/v2/finance/reads/${path}${suffix}`,
      {},
      bookId
        ? { ...options, headers: { "x-book-id": bookId, ...options.headers } }
        : options,
    ),
  );
}

export async function readItems<T>(
  path: string,
  params: Params = {},
  options: CallOptions = {},
  bookId?: string | null,
): Promise<Page<T>> {
  const body = await readData<{ items?: T[]; next_cursor?: string | null }>(
    path,
    params,
    options,
    bookId,
  );
  // An answer without items is not an empty list: say it could not be read.
  if (!body || !Array.isArray(body.items))
    throw new Error("The server did not send a list.");
  return { items: body.items, next_cursor: body.next_cursor ?? null };
}

function succeeded(result: ExecutionResult): boolean {
  return result.receipt?.state === "SUCCEEDED";
}

function failureReason(result: ExecutionResult): string {
  return (
    result.receipt?.error_reason ??
    result.receipt?.error_code ??
    "It did not go through. Nothing was recorded."
  );
}

function resultOf(result: ExecutionResult): Record<string, unknown> {
  const value = result.receipt?.result;
  return value && typeof value === "object" && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : {};
}

/** A command whose receipt must say SUCCEEDED; anything else throws the
 * server's reason, so no screen reports a refusal as done. */
export async function runPurchaseCommand(
  operation: string,
  payload: JsonRecord,
  key: string,
  bookId?: string | null,
): Promise<Record<string, unknown>> {
  const result = await financeV2Api.commandWithRecovery(
    operation,
    payload,
    key,
    bookId ? { headers: { "x-book-id": bookId } } : {},
  );
  if (!succeeded(result)) throw new CommandRefused(failureReason(result));
  return resultOf(result);
}

/** A definite "no": nothing was written, so the next try is a new attempt. */
export const isRefusal = answered;

export const purchaseKeys = {
  /** The root bill writes invalidate. */
  moneyOut: (tenant: string) =>
    [...workspaceKeys.tenant(tenant), "money-out"] as const,
  payments: (tenant: string) =>
    [...purchaseKeys.moneyOut(tenant), "payments"] as const,
  vendorCredits: (tenant: string, bookId: string | null) =>
    [...purchaseKeys.moneyOut(tenant), "vendor-credits", bookId] as const,
};

// ---------------------------------------------------------------------------
// manual bill: form and checks
// ---------------------------------------------------------------------------

/** The currencies a document form offers, besides the books' own. */
export const CURRENCIES = [
  "INR",
  "USD",
  "EUR",
  "GBP",
  "AUD",
  "CAD",
  "SGD",
  "AED",
  "JPY",
  "CHF",
  "CNY",
  "HKD",
  "NZD",
  "ZAR",
];

export interface BillLineDraft {
  /** Local row identity; never sent. */
  rowId: number;
  description: string;
  quantity: string;
  unitPrice: string;
  accountId: string;
  /** The catalog item the line was picked from, if any. */
  itemId: string;
  uomCode: string | null;
  /** The order line this bill line bills (`po-line:<id>`). */
  sourceLineRef: string | null;
}

/** What an expense already held when the person chose to enter it as a bill. Not
 * its amount: that is what was paid, tax included, and a bill's price is not. */
export interface BillStart {
  vendorId: string;
  date: string;
  accountId: string;
  memo: string;
}

let started: BillStart | null = null;

/** Hands an expense's values to the bill form about to open. Not in its link:
 * a link loses an "&" in a memo. */
export function handBill(start: BillStart): void {
  started = start;
}

export const heldBill = (): BillStart | null => started;

/** The form has taken them: the next bill starts empty. */
export function dropBill(): void {
  started = null;
}

export interface BillForm {
  vendorId: string;
  vendorReference: string;
  invoiceDate: string;
  dueDate: string;
  currency: string | null;
  memo: string;
  lines: BillLineDraft[];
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
}

export const MAX_REFERENCE_LENGTH = 127;

function isCalendarDate(value: string): boolean {
  if (!/^\d{4}-\d{2}-\d{2}$/.test(value)) return false;
  const parsed = new Date(`${value}T00:00:00Z`);
  return (
    !Number.isNaN(parsed.getTime()) &&
    parsed.toISOString().slice(0, 10) === value
  );
}

/** Quantities and prices: a plain positive decimal with at most four places. */
export function positiveDecimalError(raw: string, what: string): string | null {
  const value = raw.trim();
  if (!value) return `Enter the ${what}.`;
  if (!isMoneyString(value) || value.startsWith("-"))
    return `Use digits and a decimal point only for the ${what}.`;
  if ((value.split(".")[1] ?? "").length > 4)
    return `Use at most 4 decimal places for the ${what}.`;
  if (scaledMoney(value) === 0n) return `The ${what} must be more than zero.`;
  return null;
}

export function validateBill(form: BillForm): BillErrors {
  const errors: BillErrors = { lines: {} };
  if (!form.vendorId) errors.vendor = "Choose the vendor this bill is from.";
  const reference = form.vendorReference.trim();
  if (!reference) errors.vendorReference = "Enter the vendor's invoice number.";
  else if (reference.length > MAX_REFERENCE_LENGTH)
    errors.vendorReference = `Use ${MAX_REFERENCE_LENGTH} characters or fewer.`;
  if (!form.invoiceDate) errors.invoiceDate = "Enter the invoice date.";
  else if (!isCalendarDate(form.invoiceDate))
    errors.invoiceDate = "Enter a valid date.";
  if (form.dueDate) {
    if (!isCalendarDate(form.dueDate)) errors.dueDate = "Enter a valid date.";
    else if (
      isCalendarDate(form.invoiceDate) &&
      form.dueDate < form.invoiceDate
    )
      errors.dueDate = "The due date can't be before the invoice date.";
  }
  if (!form.currency) errors.currency = "Choose a currency.";
  form.lines.forEach((line, index) => {
    const found: LineErrors = {};
    if (!line.description.trim())
      found.description = "Describe what was billed.";
    const quantity = positiveDecimalError(line.quantity, "quantity");
    if (quantity) found.quantity = quantity;
    const price = positiveDecimalError(line.unitPrice, "unit price");
    if (price) found.unitPrice = price;
    if (Object.keys(found).length > 0) errors.lines[index] = found;
  });
  return errors;
}

export function hasBillErrors(errors: BillErrors): boolean {
  const { lines, ...fields } = errors;
  return Object.values(fields).some(Boolean) || Object.keys(lines).length > 0;
}

// ---------------------------------------------------------------------------
// manual bill: commands
//
// Keys come from the content, so a retry after a lost answer never makes a
// second draft, bill or vendor. The `epoch` names one opening of the form and moves
// on only after a recorded "no": the next equal entry is a new one.
// ---------------------------------------------------------------------------

/** `commercial.document.draft` with `kind: "BILL"`. The key also covers the
 * vendor reference and date, so two bills with equal lines are two drafts. */
export function draftManualBill(
  form: BillForm,
  bookId: string,
  epoch: string,
): Promise<ExecutionResult> {
  const reference = form.vendorReference.trim();
  const payload: JsonRecord = {
    kind: "BILL",
    party_id: form.vendorId,
    book_id: bookId,
    series_id: null,
    currency: form.currency ?? "",
    payment_terms_id: null,
    due_date: form.dueDate || null,
    original_header_id: null,
    independent_credit_reason: null,
    doc_discount_percent: null,
    doc_discount_amount: null,
    memo: form.memo.trim() || `Vendor bill ${reference}`,
    source_channel: "API",
    lines: form.lines.map((line) => ({
      catalog_item_id: line.itemId || null,
      description: line.description.trim(),
      quantity: line.quantity.trim(),
      unit_price: line.unitPrice.trim(),
      uom_code: line.uomCode,
      discount_percent: null,
      tax_code: null,
      tax_mode: null,
      account_id: line.accountId || null,
      dimension_set_id: null,
      source_line_ref: line.sourceLineRef,
    })),
  };
  return financeV2Api.commandWithRecovery(
    "commercial.document.draft",
    payload,
    commandIdempotencyKey("bill.manual.draft", {
      payload,
      vendor_reference: reference,
      vendor_invoice_date: form.invoiceDate,
      epoch,
    }),
    { headers: { "x-book-id": bookId } },
  );
}

/** `payables.bill.register` over a saved draft. */
export function registerManualBill(
  input: {
    headerId: string;
    vendorReference: string;
    invoiceDate: string;
    beneficiaryId: string | null;
  },
  epoch: string,
): Promise<ExecutionResult> {
  const spec = {
    header_id: input.headerId,
    vendor_reference: input.vendorReference.trim(),
    vendor_invoice_date: input.invoiceDate,
    beneficiary_id: input.beneficiaryId,
  };
  return registerBill(
    spec,
    commandIdempotencyKey("bill.manual.register", { ...spec, epoch }),
  );
}

export type RegisterOutcome =
  | { kind: "registered"; billId: string }
  /** Flagged as a likely duplicate: the duplicate screen decides. */
  | { kind: "suspect"; billId: string }
  /** The same vendor reference and amount were already on file. */
  | { kind: "already"; billId: string }
  /** Same reference, different amount or date: no bill was created. */
  | { kind: "conflict"; existingBillId: string | null }
  | { kind: "unknown" };

export function readRegisterOutcome(result: ExecutionResult): RegisterOutcome {
  const payload = resultOf(result);
  const bill =
    payload.bill && typeof payload.bill === "object"
      ? (payload.bill as Record<string, unknown>)
      : null;
  const billId = typeof bill?.bill_id === "string" ? bill.bill_id : null;
  const duplicateOf =
    typeof payload.duplicate_of_bill_id === "string"
      ? payload.duplicate_of_bill_id
      : null;
  if (payload.duplicate_conflict === true)
    return { kind: "conflict", existingBillId: duplicateOf };
  if (!billId) return { kind: "unknown" };
  if (payload.suspect_of_bill_id || bill?.duplicate_state === "SUSPECT")
    return { kind: "suspect", billId };
  if (payload.created === false && duplicateOf)
    return { kind: "already", billId };
  return { kind: "registered", billId };
}

/** What "Save and approve" needs, the register before it included. */
export const APPROVE_CAPABILITIES = [
  "bill:draft",
  "bill:approve",
  "bill:post",
] as const;

const words = (error: unknown): string =>
  error instanceof Error ? error.message : "Something went wrong.";

class Stopped extends Error {}

async function step(
  attempts: { current: number },
  stopped: (reason: string) => string,
  run: () => Promise<ExecutionResult>,
): Promise<void> {
  let result: ExecutionResult;
  try {
    result = await run();
  } catch (error) {
    if (isRefusal(error)) attempts.current += 1;
    throw new Stopped(stopped(words(error)));
  }
  if (!succeeded(result)) {
    attempts.current += 1;
    throw new Stopped(stopped(failureReason(result)));
  }
}

/** Submit, approve and post a saved bill, from wherever the server says it is.
 * Returns null once posted, otherwise where it stopped and why. */
export async function approveBill(
  input: { billId: string; accountingDate: string; bookId: string },
  attempts: { current: number },
): Promise<string | null> {
  const { billId, accountingDate, bookId } = input;
  const read = async () => (await moneyOutReads.getBill(billId)).bill;
  const key = (operation: string, extra: Record<string, number> = {}) =>
    commandIdempotencyKey(`bill.approve.${operation}`, {
      bill_id: billId,
      accounting_date: accountingDate,
      epoch: attempts.current,
      ...extra,
    });
  try {
    let bill = await read();
    if (bill.duplicate_state === "SUSPECT")
      return "Saved. It looks like a duplicate, so it was not sent for approval.";
    if (bill.lifecycle === "RECEIVED") {
      await step(
        attempts,
        (reason) => `Saved, not sent for approval. ${reason}`,
        () => submitBill(billId, accountingDate, key("submit")),
      );
      bill = await read();
    }
    if (bill.lifecycle === "SUBMITTED") {
      await step(
        attempts,
        (reason) =>
          /self_approval|not_an_approver/.test(reason)
            ? "Saved and sent for approval. Another person has to approve it."
            : `Saved and sent for approval, not approved. ${reason}`,
        () => decideBill(billId, "APPROVE", null, key("decide")),
      );
      bill = await read();
      if (bill.lifecycle === "SUBMITTED")
        return "Saved and sent for approval. It is waiting for another approval.";
    }
    if (bill.lifecycle === "APPROVED") {
      // Posting is gated by the commercial header's version, not the bill's.
      const header = await moneyOutReads.getCommercialHeader(bill.header_id);
      const version = Number(header.row_version);
      const approved = bill;
      await step(
        attempts,
        (reason) =>
          /match_pending/.test(reason)
            ? "Approved, not posted. Its match to the purchase order is waiting for a decision."
            : `Approved, not posted. ${reason}`,
        () =>
          postBill(
            {
              bill_id: billId,
              header_id: approved.header_id,
              book_id: approved.book_id ?? bookId,
              accounting_date:
                approved.planned_accounting_date ?? accountingDate,
              expected_version: version,
            },
            key("post", { version }),
          ),
      );
      bill = await read();
    }
    return bill.lifecycle === "POSTED"
      ? null
      : `Saved, not posted. The bill is ${bill.lifecycle.toLowerCase()}.`;
  } catch (error) {
    if (error instanceof Stopped) return error.message;
    return `Saved. Its state couldn’t be checked. ${words(error)}`;
  }
}

/** `commercial.party.create` with the VENDOR role. */
export async function createVendor(
  input: { name: string; email: string },
  epoch: string,
): Promise<string> {
  const email = input.email.trim();
  const payload: JsonRecord = {
    display_name: input.name.trim(),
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
  const out = await runPurchaseCommand(
    "commercial.party.create",
    payload,
    commandIdempotencyKey("bill.manual.vendor", { payload, epoch }),
  );
  if (typeof out.party_id !== "string" || !out.party_id)
    throw new Error("The vendor was added but couldn't be selected.");
  return out.party_id;
}

export interface Beneficiary extends PayeeDetailsStored {
  beneficiary_id: string;
  label: string;
  currency: string;
  /** Masked by the server. */
  account_display: string;
}

export const listBeneficiaries = async (
  partyId: string,
  options: CallOptions = {},
): Promise<Beneficiary[]> =>
  (
    await readItems<Beneficiary>(
      "commercial/list_beneficiaries",
      { party_id: partyId, status: "ACTIVE" },
      options,
    )
  ).items;

export interface CatalogItem {
  catalog_item_id: string;
  sku: string;
  label: string;
  uom_code: string | null;
  prices: { currency: string; unit_price: string }[];
}

export const listCatalogItems = async (
  options: CallOptions = {},
): Promise<CatalogItem[]> =>
  (
    await readItems<CatalogItem>(
      "commercial/list_catalog_items",
      { status: "ACTIVE", limit: 200 },
      options,
    )
  ).items;

// ---------------------------------------------------------------------------
// payments made
// ---------------------------------------------------------------------------

export interface PaymentRow {
  payment_id: string;
  payment_date: string;
  party_id: string | null;
  party_name: string | null;
  amount: string;
  currency: string;
  method: string | null;
  reference: string | null;
  status: "RECORDED" | "REVERSED";
}

export const listPaymentsMade = (
  filter: { q?: string; cursor?: string | null },
  options: CallOptions = {},
) =>
  readItems<PaymentRow>(
    "settlements/list_payments",
    { direction: "MADE", q: filter.q, cursor: filter.cursor, limit: 50 },
    options,
  );

// ---------------------------------------------------------------------------
// vendor credits (document kind DEBIT_NOTE)
// ---------------------------------------------------------------------------

export type VendorCreditRow = StatusDocument & { memo?: string | null };

export const listVendorCredits = (
  filter: {
    bucket?: DisplayStatus | null;
    q?: string;
    cursor?: string | null;
  } & SortParams,
  bookId: string | null,
  options: CallOptions = {},
) =>
  readItems<VendorCreditRow>(
    "commercial/list_with_status",
    {
      kind: "DEBIT_NOTE",
      bucket: filter.bucket,
      q: filter.q,
      sort: filter.sort,
      direction: filter.direction,
      cursor: filter.cursor,
      limit: 50,
    },
    options,
    bookId,
  );

export const vendorCreditTotals = async (
  bookId: string | null,
  options: CallOptions = {},
): Promise<StatusTotal[]> =>
  (
    await readItems<StatusTotal>(
      "commercial/status_totals",
      { kind: "DEBIT_NOTE" },
      options,
      bookId,
    )
  ).items;

const BILL_PAGES = 5;

/** Only a posted bill can be credited. */
export async function listCreditableBills(
  bookId: string | null,
  options: CallOptions = {},
): Promise<StatusDocument[]> {
  const found: StatusDocument[] = [];
  let cursor: string | null = null;
  for (let page = 0; page < BILL_PAGES; page++) {
    const result: Page<StatusDocument> = await readItems<StatusDocument>(
      "commercial/list_with_status",
      { kind: "BILL", cursor, limit: 50 },
      options,
      bookId,
    );
    found.push(...result.items.filter((row) => row.status === "ISSUED"));
    cursor = result.next_cursor;
    if (!cursor) break;
  }
  return found;
}

/** `commercial.document.correct`: a vendor credit for the whole bill, issued in
 * one command. With no lines the server mirrors the bill's own, so no amount is
 * rebuilt here. */
export const createVendorCredit = (
  input: {
    billHeaderId: string;
    expectedVersion: number;
    bookId: string;
    reason: string;
    accountingDate: string;
  },
  key: string,
) =>
  runPurchaseCommand(
    "commercial.document.correct",
    {
      original_header_id: input.billHeaderId,
      expected_original_version: input.expectedVersion,
      reason: input.reason,
      accounting_date: input.accountingDate,
      correction_kind: "DEBIT_NOTE",
      book_id: input.bookId,
      memo: input.reason,
      source_channel: "API",
      approval_id: null,
    },
    key,
    input.bookId,
  );
