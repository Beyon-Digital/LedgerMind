//! Payment runs (spec `.kiro/specs/payment-runs/`): approved payments grouped
//! into one bank file. Money is a decimal string with four digits, never a
//! number, and account numbers are masked displays everywhere but in the
//! downloaded file.
//!
//! Exporting is the release of the money. Only a person with `payment:release`
//! can do it, and the file is uploaded to the bank by hand. No payment is
//! recorded until `confirmPayment` ties it to a statement line.

import { ApiError } from "./errors";
import { financeV2Api, unwrapV2Read } from "./finance-v2";
import type {
  ExecutionResult,
  JsonValue,
  MoneyString,
  UuidString,
} from "./finance-v2.generated";
import { rawRequest, requestJson } from "./http";
import type { CallOptions } from "./http";
import { recordedResult } from "./receipt";

export const PAYMENT_RUN_FORMATS = [
  "PAIN_001_001_03",
  "IN_NEFT_RTGS_CSV",
] as const;
export type PaymentRunFormat = (typeof PAYMENT_RUN_FORMATS)[number];

export type PaymentRunStatus = "DRAFT" | "EXPORTED" | "CLOSED" | "CANCELLED";

export type PaymentRunLineState =
  | "INCLUDED"
  | "REMOVED"
  | "CANCELLED"
  /** Exported, and no statement line shows it yet. */
  | "IN_FILE"
  | "PAID"
  | "RETURNED";

/** Why an approved payment cannot go in a file, or why export refused one. */
export type PaymentProblem =
  | "approval_expired"
  | "pay_date_passed"
  | "no_bank_account"
  | "foreign_currency_not_supported"
  | "payee_retired"
  | "payee_changed"
  | "payee_details_not_in_vault"
  /** The payee shows another account than the one stored behind it. */
  | "payee_account_mismatch"
  /** Nobody who approved it was shown the name the file will state. */
  | "payee_name_not_shown"
  /** The file would state another name than the one approved. Export only. */
  | "payee_name_changed"
  | "bill_on_hold"
  | "bill_not_open"
  /** Another payment of the bill is in an exported file. */
  | "bill_already_being_paid";

/** How a payment made by hand was paid (`payments.prepare`, `SANDBOX`). */
export const PAID_BY = [
  "CASH",
  "CHEQUE",
  "BANK_TRANSFER",
  "UPI",
  "OTHER",
] as const;
export type PaidBy = (typeof PAID_BY)[number];

/** What `payments.prepare` and `payments.release` take for a payment made by
 * hand. With no payee, `paid_by` is required. */
export interface HandPayment {
  paid_by?: PaidBy | null;
  /** The person's own reference, at most 64 characters. Required for a cheque:
   * its number. Any other can be left for the release. */
  paid_reference?: string | null;
}

/** What the approver of a payment is shown (`impact_preview`) about who or what
 * is paid. By hand, the account and the file's name are `null`. */
export interface PaymentPreviewPayee extends HandPayment {
  payee_account: string | null;
  payee_name: string | null;
  payee_name_differs: boolean;
  vendor_name: string;
}

/** Why a payment made by hand was refused. */
export type HandPaymentRefusal =
  /** It names neither a payee nor how it was paid. */
  | "paid_by_required"
  | "cheque_number_required"
  | "paid_reference_invalid"
  /** The release gives another reference than the payment has. */
  | "paid_reference_already_given"
  /** `paid_by` or a reference on a payment that goes in a bank file. */
  | "paid_by_is_for_hand_payments"
  /** A payment that goes in a bank file names no payee. */
  | "beneficiary_required";

/** What `commercial/list_beneficiaries` says of each payee's bank details. */
export interface PayeeDetailsStored {
  /** Whether usable details are in the vault: a bank file can pay it. */
  details_stored: boolean;
}

export interface VendorTotal {
  party_id: UuidString;
  party_name: string;
  total: MoneyString;
  count: number;
}

export interface PaymentRunCandidate {
  intent_id: UuidString;
  party_id: UuidString;
  party_name: string;
  amount: MoneyString;
  currency: string;
  pay_date: string;
  /** Masked. */
  payee_account: string | null;
  /** The name the bank file states, as its approver saw it. */
  payee_name: string | null;
  /** Whether that name is not the vendor's. */
  payee_name_differs: boolean;
  /** The bills it pays, as document numbers. */
  bills: string | null;
  approval_expires_at: string | null;
  /** `null` when it can go in a run. */
  problem: PaymentProblem | null;
}

/** Approved payments that could go in one run. `count`, `total` and `vendors`
 * cover only the ones without a problem. */
export interface PaymentRunGroup {
  pay_date: string;
  bank_account_id: UuidString | null;
  bank_account_name: string | null;
  currency: string;
  book_id: UuidString;
  count: number;
  total: MoneyString;
  vendors: VendorTotal[];
  intents: PaymentRunCandidate[];
}

export interface PaymentRunSummary {
  run_id: UuidString;
  status: PaymentRunStatus;
  format: PaymentRunFormat;
  pay_date: string;
  currency: string;
  line_count: number;
  control_total: MoneyString;
  bank_account_id: UuidString;
  bank_account_name: string;
  /** Whether our own account number is stored; export needs it. */
  bank_details_stored: boolean;
  book_id: UuidString;
  file_name: string | null;
  file_sha256: string | null;
  created_by_id: UuidString;
  created_at: string;
  exported_by_id: UuidString | null;
  exported_at: string | null;
  ended_at: string | null;
  row_version: number;
  paid_count: number;
  returned_count: number;
}

export interface PaymentRunLine {
  line_id: UuidString;
  intent_id: UuidString;
  party_id: UuidString;
  party_name: string;
  /** Masked. */
  payee_account: string | null;
  /** The name the bank file states, as its approver saw it. */
  payee_name: string | null;
  /** Whether that name is not the vendor's. */
  payee_name_differs: boolean;
  amount: MoneyString;
  method: "NEFT" | "RTGS" | "TRANSFER";
  /** Sent to the bank; usually comes back in the statement line. */
  payment_reference: string;
  state: PaymentRunLineState;
  return_reason: string | null;
  payment_id: UuidString | null;
  bank_line_id: UuidString | null;
  bills: string | null;
  row_version: number;
}

export interface PaymentRun extends PaymentRunSummary {
  vendors: VendorTotal[];
  lines: PaymentRunLine[];
}

/** On `banking/review_queue` rows: the exported payments a statement line could
 * be, best first. */
export interface PaymentSuggestion {
  payment_run_line_id: UuidString;
  run_id: UuidString;
  party_name: string;
  pay_date: string;
  payment_reference: string;
  /** The line's text holds the payment reference. */
  by_reference: boolean;
}

/** A statement line that could confirm a waiting payment. */
export interface WaitingBankLine {
  bank_line_id: UuidString;
  booking_date: string;
  description: string | null;
  reference: string | null;
  payee: string | null;
  /** The line's text holds the payment reference. */
  by_reference: boolean;
}

/** A payment sent to the bank in a file and not recorded yet. */
export interface WaitingPayment {
  payment_run_line_id: UuidString;
  run_id: UuidString;
  intent_id: UuidString;
  party_id: UuidString;
  party_name: string;
  amount: MoneyString;
  currency: string;
  pay_date: string;
  exported_at: string;
  payment_reference: string;
  book_id: UuidString;
  bank_account_id: UuidString;
  bank_account_name: string;
  bills: string | null;
  row_version: number;
  /** Best first; absent when the person may not read bank lines. */
  bank_lines?: WaitingBankLine[];
}

export interface WaitingPaymentsPage {
  items: WaitingPayment[];
  next_cursor: string | null;
}

export interface CreatePaymentRunInput {
  book_id: UuidString;
  bank_account_id: UuidString;
  pay_date: string;
  format: PaymentRunFormat;
  /** 1 to 100. */
  intent_ids: UuidString[];
}

export interface BankAccountDetailsInput {
  bank_account_id: UuidString;
  account_number: string;
  /** IFSC, BIC or similar. */
  routing_code?: string;
  account_holder?: string;
}

export interface ConfirmPaymentInput {
  bank_line_id: UuidString;
  book_id: UuidString;
  payment_run_line_id: UuidString;
  memo?: string;
}

export interface PaymentRunFile {
  file_name: string;
  content_type: string;
  /** Equals the run's `file_sha256`. */
  sha256: string | null;
  blob: Blob;
}

async function read<T>(
  name: string,
  params: Record<string, string | undefined>,
  options: CallOptions,
): Promise<T> {
  const query = new URLSearchParams();
  for (const [key, value] of Object.entries(params))
    if (value !== undefined) query.set(key, value);
  const text = query.toString();
  return unwrapV2Read<T>(
    await requestJson<JsonValue>(
      `/api/v2/finance/reads/payments/${name}${text ? `?${text}` : ""}`,
      {},
      options,
    ),
  );
}

/** Commands go through the disconnect-safe helper: a lost answer is retried
 * with the SAME key, so nothing is released or recorded twice. */
async function runCommand(
  operation: string,
  payload: Record<string, JsonValue>,
  key: string,
  options: CallOptions,
): Promise<PaymentRun> {
  const done = await financeV2Api.commandWithRecovery(
    operation,
    payload,
    key,
    options,
  );
  return recordedResult<PaymentRun>(done);
}

export const paymentRuns = {
  candidates: async (options: CallOptions = {}): Promise<PaymentRunGroup[]> =>
    (await read<{ groups: PaymentRunGroup[] }>("run_candidates", {}, options))
      .groups,

  list: async (
    params: { status?: PaymentRunStatus } = {},
    options: CallOptions = {},
  ): Promise<PaymentRunSummary[]> =>
    (
      await read<{ items: PaymentRunSummary[] }>(
        "list_runs",
        { status: params.status },
        options,
      )
    ).items,

  get: (runId: UuidString, options: CallOptions = {}): Promise<PaymentRun> =>
    read<PaymentRun>("get_run", { run_id: runId }, options),

  /** Payments in exported files that no statement line has confirmed, oldest
   * pay date first. Record one with `confirmPayment`. */
  waiting: (
    params: {
      bankAccountId?: UuidString;
      cursor?: string;
      limit?: number;
    } = {},
    options: CallOptions = {},
  ): Promise<WaitingPaymentsPage> =>
    read<WaitingPaymentsPage>(
      "list_waiting",
      {
        bank_account_id: params.bankAccountId,
        cursor: params.cursor,
        limit: params.limit?.toString(),
      },
      options,
    ),

  create: (
    input: CreatePaymentRunInput,
    key: string,
    options: CallOptions = {},
  ): Promise<PaymentRun> =>
    runCommand("payments.run.create", { ...input }, key, options),

  removeLine: (
    input: {
      run_id: UuidString;
      line_id: UuidString;
      expected_version: number;
    },
    key: string,
    options: CallOptions = {},
  ): Promise<PaymentRun> =>
    runCommand("payments.run.remove_line", { ...input }, key, options),

  cancel: (
    input: { run_id: UuidString; expected_version: number },
    key: string,
    options: CallOptions = {},
  ): Promise<PaymentRun> =>
    runCommand("payments.run.cancel", { ...input }, key, options),

  /** Release every payment in the run by writing the file. Ask first, stating
   * the count, the total and that uploading the file moves the money. */
  export: (
    input: { run_id: UuidString; expected_version: number },
    key: string,
    options: CallOptions = {},
  ): Promise<PaymentRun> =>
    runCommand("payments.run.export", { ...input }, key, options),

  /** The bank did not make this payment; its bills can be paid again. */
  markReturned: (
    input: { line_id: UuidString; reason: string },
    key: string,
    options: CallOptions = {},
  ): Promise<PaymentRun> =>
    runCommand("payments.run.mark_returned", { ...input }, key, options),

  /** The file, with full account numbers in it: hand it to the person and keep
   * no copy. Each download is recorded. */
  download: async (
    runId: UuidString,
    key: string,
    options: CallOptions = {},
  ): Promise<PaymentRunFile> => {
    const response = await rawRequest(
      "/api/v2/finance/commands/payments.run.download",
      {
        method: "POST",
        body: JSON.stringify({
          idempotency_key: key,
          payload: { run_id: runId },
        }),
      },
      options,
    );
    const name = /filename="([^"]+)"/.exec(
      response.headers.get("content-disposition") ?? "",
    );
    return {
      file_name: name?.[1] ?? "payment-run",
      content_type:
        response.headers.get("content-type") ?? "application/octet-stream",
      sha256: response.headers.get("x-file-sha256"),
      blob: await response.blob(),
    };
  },

  /** Store our own account's number for payment files. Clear the number from
   * the form once this answers; it can never be read back. */
  storeBankAccountDetails: async (
    input: BankAccountDetailsInput,
    key: string,
    options: CallOptions = {},
  ): Promise<{ bank_account_id: UuidString; account_display: string }> => {
    const done = await financeV2Api.command(
      "banking.account.store_details",
      { ...input },
      key,
      options,
    );
    return recordedResult<{
      bank_account_id: UuidString;
      account_display: string;
    }>(done);
  },

  /** A statement line is the bank making this payment: record it against its
   * bills and match the line, in one step. */
  confirmPayment: (
    input: ConfirmPaymentInput,
    key: string,
    options: CallOptions = {},
  ): Promise<ExecutionResult> =>
    financeV2Api.commandWithRecovery(
      "banking.line.categorize",
      { ...input },
      key,
      options,
    ),
};

export interface PaymentLineProblem {
  line_id: UuidString;
  reason: string;
}

const LINES_REFUSED = /lines_not_exportable:([^\s()]*)/;

/** The lines a refused export names, each with its reason, so the screen can
 * mark them. Empty for any other error. */
export function exportProblems(error: unknown): PaymentLineProblem[] {
  if (!(error instanceof ApiError)) return [];
  const found = LINES_REFUSED.exec(error.message);
  return (found?.[1] ?? "").split(";").flatMap((part) => {
    const at = part.indexOf(":");
    return at > 0
      ? [{ line_id: part.slice(0, at), reason: part.slice(at + 1) }]
      : [];
  });
}
