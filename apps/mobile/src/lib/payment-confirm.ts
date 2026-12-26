//! Recording a payment the bank was told to make: a statement line and the
//! payment in the file, tied together in one command. The words are the web's
//! (`features/banking/entryWords`).

import { paymentRuns, type ConfirmPaymentInput } from "@finops/api-client";

import { recorded } from "./finance";

export const confirmPayment = (input: ConfirmPaymentInput, key: string) =>
  paymentRuns
    .confirmPayment(input, key, { headers: { "x-book-id": input.book_id } })
    .then(recorded);

const RULES: ReadonlyArray<readonly [RegExp, string]> = [
  [
    /payment_not_in_file/,
    "That payment is already paid, returned or no longer in a file.",
  ],
  [
    /payment_amount_differs/,
    "The amount differs from the payment in the file.",
  ],
  [/other_bank_account/, "That line is on another bank account."],
  [/payment_needs_money_out/, "That line is money in, not a payment."],
  [
    /confirms_payment_run/,
    "This looks like a payment from a file you exported. Refresh the list and record it.",
  ],
  [
    /line_(already_resolved|not_awaiting_review|already_categorised_differently)/,
    "This line was already dealt with.",
  ],
  [/book_mismatch/, "That line is in other books."],
  [/PERIOD_CLOSED|period_closed/, "That period is closed."],
  [/capability:/, "Your role here can’t record payments."],
];

/** Why a payment was not recorded, or null without words for it. */
export function paymentRefusal(error: unknown): string | null {
  const text = error instanceof Error ? error.message : "";
  return RULES.find(([code]) => code.test(text))?.[1] ?? null;
}
