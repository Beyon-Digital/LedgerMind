//! A payment to a vendor in the person's words: the two ways it can be paid,
//! where it stands and what comes next, who it goes to, and why a step was
//! refused. The mobile app says the same (`apps/mobile/src/lib/payment-words.ts`).

import {
  ApiError,
  PAID_BY,
  type HandPaymentRefusal,
  type JsonValue,
  type PaidBy,
} from "@finops/api-client";
import type { IconName } from "@finops/icons";

import type { PayWay } from "../../lib/pay-way";
import { PAYEE_REASONS, RUNS } from "../payment-runs/words";
import type { ApprovalRow, PaymentIntent } from "../payments/paymentsLib";

export type { PayWay };

/** What the server calls each way. Never shown. Only a `LIVE` payment can go in
 * a payment run (`payment_runs/store.rs`), and only a `SANDBOX` one can be
 * recorded: releasing a `LIVE` one parks it. */
export const WIRE_WAY = { file: "LIVE", self: "SANDBOX" } as const;

export const wayOf = (wire: string | null | undefined): PayWay =>
  wire === WIRE_WAY.file ? "file" : "self";

/** `title` and `description` offer the choice; `fact` tells anybody else of it. */
export const WAY_WORDS: Record<PayWay, { title: string; description: string; fact: string }> = {
  file: {
    title: "Pay with a bank file",
    description: "Once approved, it waits for a payment run.",
    fact: "With a bank file",
  },
  self: {
    title: "I’ll pay it myself",
    description: "Once approved, record it here.",
    fact: "By hand",
  },
};

/** How a payment made by hand was paid. */
export const PAID_BY_WORDS: Record<PaidBy, { label: string; icon: IconName; reference: string }> = {
  CASH: { label: "Cash", icon: "money", reference: "Reference" },
  CHEQUE: { label: "Cheque", icon: "document", reference: "Cheque number" },
  BANK_TRANSFER: { label: "Bank transfer", icon: "bank", reference: "Bank reference" },
  UPI: { label: "UPI", icon: "send", reference: "UPI reference" },
  OTHER: { label: "Other", icon: "more", reference: "Reference" },
};
/** The most characters a reference may have. */
export const MAX_REFERENCE = 64;

const paidBy = (code: string | null | undefined): PaidBy | null =>
  PAID_BY.find((one) => one === code) ?? null;

/** What a reference is called for the way it was paid. */
export const referenceLabel = (code: string | null | undefined): string =>
  PAID_BY_WORDS[paidBy(code) ?? "OTHER"].reference;

/** How a payment is paid, for anybody reading it: "Cheque", "With a bank file". */
export const paidHow = (payment: { connector: string; paid_by?: string | null }): string => {
  const code = wayOf(payment.connector) === "self" ? paidBy(payment.paid_by) : null;
  return code ? PAID_BY_WORDS[code].label : WAY_WORDS[wayOf(payment.connector)].fact;
};

const METHOD_WORDS: Record<string, string> = {
  MANUAL: "Recorded by hand",
  BANK_IMPORT: "From a bank statement",
};

/** How a recorded payment moved, from the code the server gives. */
export function methodWords(method: string | null | undefined): string | null {
  if (!method) return null;
  const known = paidBy(method);
  if (known) return PAID_BY_WORDS[known].label;
  if (METHOD_WORDS[method]) return METHOD_WORDS[method];
  const plain = method.toLowerCase().replace(/_/g, " ");
  return plain.charAt(0).toUpperCase() + plain.slice(1);
}

export function stateWords(lifecycle: string | null | undefined, way: PayWay): string {
  switch (lifecycle) {
    case "PREPARED":
      return "Waiting for approval";
    case "APPROVED":
      return way === "file" ? "Waiting for a payment run" : "To record";
    case "RELEASED_SANDBOX":
      return "Recorded";
    case "RELEASED_TO_FILE":
      return "In a bank file";
    case "PAID":
      return "Paid";
    case "FILE_RETURNED":
      return "Returned by the bank";
    case "RELEASE_DISABLED":
      return "Not paid";
    case "REJECTED":
      return "Rejected";
    case "CANCELLED":
      return "Cancelled";
    default:
      return "Unknown";
  }
}

export interface NextStep {
  /** Where the payment goes next. */
  words: string | null;
  label: string;
  href: string;
}

/** What comes after where the payment stands, and the page for it. */
export function nextStep(
  intent: Pick<PaymentIntent, "intent_id" | "lifecycle" | "connector">,
): NextStep {
  const at = (page: string) => `/app/money/payments/${page}?intent=${intent.intent_id}`;
  const again = { label: "Open payments", href: "/app/money/payments" };
  switch (intent.lifecycle) {
    case "PREPARED":
      return { words: null, label: "Open approval", href: at("approve") };
    case "APPROVED":
      return wayOf(intent.connector) === "file"
        ? {
            words: "Next, put it in a payment run. The run makes the file for your bank.",
            label: "Payment runs",
            href: RUNS,
          }
        : {
            words: "Next, pay the vendor and record it.",
            label: "Record payment",
            href: at("release"),
          };
    case "RELEASED_TO_FILE":
      return {
        words: "It counts as paid when your bank statement shows it.",
        label: "Payment runs",
        href: RUNS,
      };
    case "RELEASED_SANDBOX":
    case "PAID":
      return { words: null, label: "View payment", href: at("settled") };
    case "FILE_RETURNED":
    case "RELEASE_DISABLED":
      return { words: "Its bills are still owed. Prepare it again.", ...again };
    default:
      return { words: null, ...again };
  }
}

/** Who a payment goes to, as its approval keeps it. */
export interface PayeeShown {
  vendor: string | null;
  /** Masked. */
  account: string | null;
  /** The name the bank file will state. Only a file states one. */
  name: string | null;
  differs: boolean;
  /** How it is paid by hand, and the person's own reference. */
  paidBy: PaidBy | null;
  reference: string | null;
}

const text = (value: unknown): string | null =>
  typeof value === "string" && value.trim() ? value : null;

export function payeeShown(
  approval: Pick<ApprovalRow, "impact_preview"> | null | undefined,
): PayeeShown {
  const preview = (approval?.impact_preview ?? {}) as Record<string, JsonValue>;
  return {
    vendor: text(preview.vendor_name),
    account: text(preview.payee_account),
    name: text(preview.payee_name),
    differs: preview.payee_name_differs === true,
    paidBy: paidBy(text(preview.paid_by)),
    reference: text(preview.paid_reference),
  };
}

/** Said beside an account whose name in the bank file is not the vendor's. */
export const differsWords = (name: string, vendor: string | null): string =>
  vendor
    ? `The bank file will name “${name}”, not “${vendor}”.`
    : `The bank file will name “${name}”, which is not the vendor’s name.`;

/** Every refusal of a payment made by hand: a new one does not compile until it
 * has words. */
export const HAND_REFUSALS: Record<HandPaymentRefusal, string> = {
  paid_by_required: "Choose how it’s paid: cash, cheque, bank transfer, UPI or other.",
  cheque_number_required: "Enter the cheque number.",
  paid_reference_invalid: `Use up to ${MAX_REFERENCE} characters for the reference, on one line.`,
  paid_reference_already_given: "This payment already has another reference. Open it again.",
  paid_by_is_for_hand_payments:
    "A bank file pays this, so it takes no cheque number or reference. Open it again.",
  beneficiary_required: "Choose the vendor’s bank account, or pay it yourself.",
};

const REASONS: ReadonlyArray<readonly [RegExp, string]> = [
  ...PAYEE_REASONS,
  ...Object.entries(HAND_REFUSALS).map(([code, words]) => [new RegExp(code), words] as const),
  [/self_approval/, "You prepared this payment, so somebody else has to approve it."],
  [
    /beneficiary_inactive/,
    "The payee’s bank details are no longer in use. Choose another account.",
  ],
  [/approval_expired/, "The approval has lapsed. Prepare the payment again."],
  [/in_payment_run/, "This payment is in a payment run, so the run’s bank file pays it."],
  [/lifecycle:|approval_state:/, "This payment has moved on. Open it again."],
  [/item_open_amount|item_not_open/, "A bill it pays is owed less than this now. Check the bills."],
  [/currency_mismatch/, "The bills are in different currencies."],
  [
    /bank_detail_vault|bank_detail_missing/,
    "Bank details can’t be read on this server. Ask your administrator to set FINANCE_SECRETS_KEY.",
  ],
  [/person_required/, "Only a person can do this."],
];

/** Why a step was refused, in words where there are some. */
export function stepRefusal(error: unknown): string {
  const message = error instanceof Error ? error.message : "";
  const found = `${error instanceof ApiError ? (error.code ?? "") : ""} ${message}`;
  return (
    REASONS.find(([reason]) => reason.test(found))?.[1] ??
    (message || "The action did not complete.")
  );
}
