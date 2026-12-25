//! Payment runs in plain words: where a run and each payment in it stand, and
//! why something was refused. The app makes a file; the bank moves the money, and
//! only the bank statement shows that it did.

import {
  ApiError,
  formatAmount,
  sumMoney,
  type PaymentRunCandidate,
  type PaymentRunFormat,
  type PaymentRunGroup,
  type PaymentRunLineState,
  type PaymentRunSummary,
  type VendorTotal,
} from "@finops/api-client";

import { formatDate } from "../../lib/dates";
import { queryError } from "../../lib/ui-hooks";
import { inWords } from "../common/list";

export const RUNS = "/app/money/payments/runs";
export const runHref = (runId: string): string => `${RUNS}/${encodeURIComponent(runId)}`;

/** The most payments one run holds. */
export const MAX_LINES = 100;

export const payDate = (iso: string): string => formatDate(iso, { dateStyle: "medium" }) ?? iso;
export const payments = (count: number): string =>
  `${count} ${count === 1 ? "payment" : "payments"}`;
export const vendorCount = (count: number): string =>
  `${count} ${count === 1 ? "vendor" : "vendors"}`;

export const LINE_WORDS: Record<PaymentRunLineState, string> = {
  INCLUDED: "Ready",
  REMOVED: "Taken out",
  CANCELLED: "Cancelled",
  IN_FILE: "Not on a statement yet",
  PAID: "Paid",
  RETURNED: "Returned",
};

/** Where a run stands. An exported run says how much the statement shows. */
export function runWords(
  run: Pick<PaymentRunSummary, "status" | "line_count" | "paid_count" | "returned_count">,
): string {
  switch (run.status) {
    case "DRAFT":
      return "Not exported";
    case "CANCELLED":
      return "Cancelled";
    case "CLOSED":
      return run.returned_count > 0
        ? `Done · ${run.paid_count} paid, ${run.returned_count} returned`
        : "Paid";
    default:
      return run.paid_count + run.returned_count === 0
        ? "Exported"
        : `Exported · ${run.paid_count} of ${run.line_count} paid`;
  }
}

export const FORMAT_WORDS: Record<PaymentRunFormat, string> = {
  IN_NEFT_RTGS_CSV: "NEFT and RTGS (CSV)",
  PAIN_001_001_03: "ISO 20022 (pain.001)",
};

/** The files a currency can use, the likelier first. */
export const formatsFor = (currency: string): PaymentRunFormat[] =>
  currency === "INR" ? ["IN_NEFT_RTGS_CSV", "PAIN_001_001_03"] : ["PAIN_001_001_03"];

/** Why a payee cannot be paid as it stands, and what to do next. The approval and
 * record screens say the same. */
export const PAYEE_REASONS: ReadonlyArray<readonly [RegExp, string]> = [
  [
    /payee_details_not_in_vault/,
    "The payee’s account number is not stored. Add their bank details, then prepare the payment again.",
  ],
  [
    /payee_account_mismatch/,
    "The account shown for this payee is not the one stored. Don’t pay it. Add their bank details again, then prepare the payment again.",
  ],
  [
    /payee_name_not_shown/,
    "Nobody was shown the name the bank file will state. Prepare the payment again.",
  ],
  [
    /payee_name_changed/,
    "The name on the payee’s account is not the one that was approved. Check their bank details, then prepare the payment again.",
  ],
  [
    /beneficiary_moved/,
    "The payee’s bank details changed since this was prepared. Check them, then prepare the payment again.",
  ],
];

/** Why a payment or a run cannot go on, by the server's reason. */
const REASONS: ReadonlyArray<readonly [RegExp, string]> = [
  [/approval_expired/, "The approval has lapsed. Prepare it again."],
  [/pay_date_passed/, "The pay date has passed. Prepare it again."],
  [/no_bank_account/, "It names no bank account to pay from."],
  [/foreign_currency_not_supported/, "Only your books’ currency can go in a file."],
  [/payee_retired/, "The payee’s bank details are no longer in use."],
  ...PAYEE_REASONS,
  [/payee_changed/, "The payee’s bank details changed after approval. Prepare it again."],
  [/payee_name_unreadable/, "The payee’s name has no letters a bank file can hold."],
  [/bill_on_hold/, "A bill it pays is on hold."],
  [/bill_not_open/, "A bill it pays is no longer open."],
  [/bill_already_being_paid/, "Another exported file already pays the bill."],
  [/payment_not_available/, "That payment is already in a run or can no longer be paid."],
  [/other_pay_date/, "One of these has another pay date."],
  [/other_bank_account/, "One of these is paid from another bank account."],
  [/format_is_for_rupees/, "NEFT and RTGS files are for rupees only."],
  [/not_whole_minor_units/, "The amount has more decimals than the currency allows."],
  [/run_not_draft/, "This run was already exported or cancelled. Reload it."],
  [/run_is_empty/, "There is no payment left in this run."],
  [/paying_account_details_missing/, "Add your own account number first."],
  [/paying_account:/, "Your own account details don’t fit this file. Add them again."],
  [/ifsc_invalid/, "The payee’s IFSC is not valid."],
  [/account_number_invalid/, "The payee’s account number is not valid."],
  [/bic_invalid/, "The payee’s SWIFT code is not valid."],
  [/person_required/, "Only a person can do this."],
  [
    /feature_unavailable:bank_detail_vault|vault_(not_configured|unavailable)/,
    "Bank details can’t be read on this server. Ask your administrator to set FINANCE_SECRETS_KEY.",
  ],
  [/file_digest|sha256/, "The file no longer matches what was exported. Don’t use it."],
  [/capability:payment:release/, "Someone who can release payments has to do this."],
  [/VERSION_CONFLICT/, "This run changed. Check it and try again."],
];

export const reasonWords = (reason: string): string =>
  REASONS.find(([pattern]) => pattern.test(reason))?.[1] ?? inWords(new Error(reason));

export function runRefusal(error: unknown): string {
  if (!(error instanceof ApiError)) return queryError(error);
  const text = `${error.code ?? ""} ${error.message}`;
  return REASONS.find(([pattern]) => pattern.test(text))?.[1] ?? inWords(error);
}

/** The payments one file could hold: same day, account, currency and books. */
export const groupKey = (group: PaymentRunGroup): string =>
  [group.pay_date, group.bank_account_id ?? "", group.currency, group.book_id].join("|");

/** An exact sum as wire text, which has no thousands separators. */
const plainSum = (amounts: readonly string[]): string => sumMoney([...amounts]).replaceAll(",", "");

/** What the chosen payments come to, in all and for each vendor. */
export function totalsOf(chosen: readonly PaymentRunCandidate[]): {
  total: string;
  vendors: VendorTotal[];
} {
  const byVendor = new Map<string, PaymentRunCandidate[]>();
  for (const intent of chosen) {
    byVendor.set(intent.party_id, [...(byVendor.get(intent.party_id) ?? []), intent]);
  }
  return {
    total: plainSum(chosen.map((intent) => intent.amount)),
    vendors: [...byVendor.values()].map((intents) => ({
      party_id: intents[0]!.party_id,
      party_name: intents[0]!.party_name,
      count: intents.length,
      total: plainSum(intents.map((intent) => intent.amount)),
    })),
  };
}

export const money = (amount: string, currency: string): string => formatAmount(amount, currency);
