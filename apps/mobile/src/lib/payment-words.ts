//! A payment to a vendor in the person's words, the same as the web's: the two
//! ways it can be paid, where it stands, who it goes to, and why it was refused.

import { ApiError } from "@finops/api-client";

import { commandErrorText, type ApprovalRow } from "./payments";

/** `file`: a payment run's bank file pays it, and the run is made on the web.
 * `self`: the person pays it from their bank and records it here. The app sends
 * no money either way. */
export type PayWay = "file" | "self";

/** What the server calls each way. Never shown. */
export const WIRE_WAY = { file: "LIVE", self: "SANDBOX" } as const;

export const wayOf = (wire: string | null | undefined): PayWay =>
  wire === WIRE_WAY.file ? "file" : "self";

export const WAY_WORDS: Record<PayWay, { title: string; next: string }> = {
  file: {
    title: "Pay with a bank file",
    next: "In a payment run, on the web",
  },
  self: { title: "I’ll pay it myself", next: "Then Record payment" },
};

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
  };
}

/** Whether a person has been shown all they approve. The server refuses a file
 * payment whose name nobody was shown. */
export const payeeKnown = (payee: PayeeShown, way: PayWay): boolean =>
  payee.account !== null && (way === "self" || payee.name !== null);

export const paidTo = (vendor: string | null | undefined): string =>
  vendor ? `Pay ${vendor}` : "Payment";

const REFUSALS: ReadonlyArray<readonly [RegExp, string]> = [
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

/** How a payment got into the books. */
const METHODS: Record<string, string> = {
  [WIRE_WAY.self]: "Recorded by hand",
  MANUAL: "Recorded by hand",
  BANK_IMPORT: "From a bank statement",
};

export const methodWords = (method: string | null): string | null =>
  method ? (METHODS[method] ?? titled(method)) : null;

const titled = (code: string) => {
  const plain = code.replace(/_/g, " ").toLowerCase();
  return plain.charAt(0).toUpperCase() + plain.slice(1);
};

/** A reference somebody gave; one the server made of an id says nothing. */
export const givenReference = (reference: string | null): string | null =>
  reference && !/[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-/i.test(reference)
    ? reference
    : null;
