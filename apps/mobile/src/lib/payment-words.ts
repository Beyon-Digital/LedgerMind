//! A payment to a vendor in the person's words, the same as the web's: the two
//! ways it can be paid, where it stands, who it goes to, and why it was refused.

import {
  ApiError,
  PAID_BY,
  type HandPaymentRefusal,
  type PaidBy,
} from "@finops/api-client";
import type { IconName } from "@finops/icons";

import { commandErrorText, type ApprovalRow } from "./payments";

/** `file`: a payment run's bank file pays it, and the run is made on the web.
 * `self`: the person pays it from their bank and records it here. The app sends
 * no money either way. */
export type PayWay = "file" | "self";

/** What the server calls each way. Never shown. */
export const WIRE_WAY = { file: "LIVE", self: "SANDBOX" } as const;

export const wayOf = (wire: string | null | undefined): PayWay =>
  wire === WIRE_WAY.file ? "file" : "self";

/** `title` and `next` offer the choice; `fact` tells anybody else of it. */
export const WAY_WORDS: Record<
  PayWay,
  { title: string; next: string; fact: string }
> = {
  file: {
    title: "Pay with a bank file",
    next: "In a payment run, on the web",
    fact: "With a bank file",
  },
  self: {
    title: "I’ll pay it myself",
    next: "Then Record payment",
    fact: "By hand",
  },
};

/** How a payment made by hand is paid, and what its reference is called. */
export const PAID_BY_WORDS: Record<
  PaidBy,
  { label: string; icon: IconName; reference: string }
> = {
  CASH: { label: "Cash", icon: "money", reference: "Reference" },
  CHEQUE: { label: "Cheque", icon: "document", reference: "Cheque number" },
  BANK_TRANSFER: {
    label: "Bank transfer",
    icon: "bank",
    reference: "Bank reference",
  },
  UPI: { label: "UPI", icon: "send", reference: "UPI reference" },
  OTHER: { label: "Other", icon: "more", reference: "Reference" },
};

/** The most characters a reference may have. */
export const MAX_REFERENCE = 64;

const paidByOf = (code: unknown): PaidBy | null =>
  PAID_BY.find((each) => each === code) ?? null;

/** What a reference is called for the way it was paid. */
export const referenceLabel = (code: string | null | undefined): string =>
  PAID_BY_WORDS[paidByOf(code) ?? "OTHER"].reference;

/** How a payment is paid, for anybody reading it: "Cheque", "With a bank file". */
export function paidHow(payment: {
  connector: string;
  paid_by?: string | null;
}): string {
  const way = wayOf(payment.connector);
  const by = way === "self" ? paidByOf(payment.paid_by) : null;
  return by ? PAID_BY_WORDS[by].label : WAY_WORDS[way].fact;
}

export function stateWords(
  lifecycle: string | null | undefined,
  way: PayWay,
): string {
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
      return "Not paid. Prepare it again.";
    case "REJECTED":
      return "Rejected";
    case "CANCELLED":
      return "Cancelled";
    default:
      return "Unknown";
  }
}

/** Who a payment goes to, as its approval keeps it. */
export interface PayeeShown {
  vendor: string | null;
  /** Masked. */
  account: string | null;
  /** The name the bank file will state; only a file states one. */
  name: string | null;
  differs: boolean;
  /** By hand: how it is paid, and the person's own reference. */
  paidBy: PaidBy | null;
  reference: string | null;
}

const text = (value: unknown): string | null =>
  typeof value === "string" && value.trim() ? value : null;

export function payeeShown(
  approval: Pick<ApprovalRow, "impact_preview"> | null | undefined,
): PayeeShown {
  const preview = approval?.impact_preview ?? {};
  return {
    vendor: text(preview.vendor_name),
    account: text(preview.payee_account),
    name: text(preview.payee_name),
    differs: preview.payee_name_differs === true,
    paidBy: paidByOf(preview.paid_by),
    reference: text(preview.paid_reference),
  };
}

/** Whether a person has been shown all they approve. The server refuses a file
 * payment whose name nobody was shown; one made by hand goes to no account we
 * know, only to a vendor. */
export const payeeKnown = (payee: PayeeShown, way: PayWay): boolean =>
  way === "self"
    ? payee.vendor !== null
    : payee.account !== null && payee.name !== null;

/** "Cheque 000412", for a row; nothing for a bank file. */
export const byHand = ({ paidBy, reference }: PayeeShown): string | null =>
  paidBy
    ? [PAID_BY_WORDS[paidBy].label, reference].filter(Boolean).join(" ")
    : null;

export const paidTo = (vendor: string | null | undefined): string =>
  vendor ? `Pay ${vendor}` : "Payment";

/** Every refusal of a payment made by hand: a new one does not compile until it
 * has words. */
export const HAND_REFUSALS: Record<HandPaymentRefusal, string> = {
  paid_by_required:
    "Choose how it’s paid: cash, cheque, bank transfer, UPI or other.",
  cheque_number_required: "Enter the cheque number.",
  paid_reference_invalid: `Use up to ${MAX_REFERENCE} characters for the reference, on one line.`,
  paid_reference_already_given:
    "This payment already has another reference. Open it again.",
  paid_by_is_for_hand_payments:
    "A bank file pays this, so it takes no cheque number or reference. Open it again.",
  beneficiary_required:
    "A bank file needs the vendor’s bank account. Add it, or pay it yourself.",
};

const REFUSALS: ReadonlyArray<readonly [RegExp, string]> = [
  ...Object.entries(HAND_REFUSALS).map(
    ([code, words]) => [new RegExp(code), words] as const,
  ),
  [
    /self_approval/,
    "You prepared this payment, so somebody else has to approve it.",
  ],
  [
    /payee_details_not_in_vault/,
    "The payee’s account number is not stored. Add their bank details.",
  ],
  [
    /payee_account_mismatch/,
    "The account shown for this payee is not the one stored. Don’t pay it. Add their bank details again.",
  ],
  [
    /payee_name_not_shown/,
    "This was prepared before the payee’s name could be checked. Prepare it again.",
  ],
  [
    /payee_name_changed/,
    "The name on the payee’s account changed after approval. Prepare it again.",
  ],
  [
    /beneficiary_moved/,
    "The payee’s bank details changed since this was prepared. Prepare it again.",
  ],
  [
    /beneficiary_inactive/,
    "The payee’s bank details are no longer in use. Add them again.",
  ],
  [/approval_expired/, "The approval has lapsed. Prepare it again."],
  [
    /in_payment_run/,
    "This payment is in a payment run, so the run’s bank file pays it.",
  ],
  [/lifecycle:|approval_state:/, "This payment has moved on. Open it again."],
  [
    /item_open_amount|item_not_open/,
    "A bill it pays is owed less than this now. Check the bills.",
  ],
  [/currency_mismatch/, "The bills are in different currencies."],
  [
    /bank_detail_vault|bank_detail_missing/,
    "Bank details can’t be read on this server.",
  ],
  [/person_required/, "Only a person can do this."],
  [/PERIOD_CLOSED|period_closed/, "That period is closed."],
  [/capability:/, "Your role here can’t do this."],
];

/** Why a step was refused, in words where there are some. */
export function stepRefusal(error: unknown): string {
  const found = `${error instanceof ApiError ? (error.code ?? "") : ""} ${
    error instanceof Error ? error.message : ""
  }`;
  return (
    REFUSALS.find(([reason]) => reason.test(found))?.[1] ??
    commandErrorText(error)
  );
}

/** How a payment not made by hand here got into the books. */
const METHODS: Record<string, string> = {
  [WIRE_WAY.self]: "Recorded by hand",
  MANUAL: "Recorded by hand",
  BANK_IMPORT: "From a bank statement",
};

export function methodWords(method: string | null | undefined): string | null {
  if (!method) return null;
  const by = paidByOf(method);
  return by ? PAID_BY_WORDS[by].label : (METHODS[method] ?? titled(method));
}

const titled = (code: string) => {
  const plain = code.replace(/_/g, " ").toLowerCase();
  return plain.charAt(0).toUpperCase() + plain.slice(1);
};

/** A reference somebody gave; one the server made of an id says nothing. */
export const givenReference = (
  reference: string | null | undefined,
): string | null =>
  reference && !/[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-/i.test(reference)
    ? reference
    : null;
