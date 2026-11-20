//! Refusals from the purchase order commands, said in words with what to do
//! next. The server answers with a machine reason (`submit_requires_draft:APPROVED`);
//! a person never sees it. Each rule matches the reason text and gives one
//! sentence; anything unknown falls back to the caller's own sentence, never the
//! raw reason.

import { isOutcomeUnknown } from "../inventory/errors";

/** Shown when a command's outcome could not be learned (the connection dropped
 * and the server's record could not be read). The same key makes the next
 * attempt record it once. */
const UNKNOWN_SENTENCE =
  "The connection dropped, so we could not confirm whether this was recorded. Try again to find out. It will be recorded once, not twice.";

const UUID = [8, 4, 4, 4, 12].map((n) => `[0-9a-f]{${n}}`).join("-");

const RULES: ReadonlyArray<readonly [RegExp, string]> = [
  [/lines_required/, "Add at least one line."],
  [/party_not_vendor/, "That party is not set up as a vendor. Choose another vendor."],
  [/description_invalid/, "Each line needs a description of 1 to 512 characters."],
  [/line_kind_invalid/, "One of the lines has a type the server does not know. Reload the page."],
  [/over_tolerance_invalid/, "The over-receipt tolerance must be a percentage from 0 up to 100."],
  [/decimal_scale_exceeded|quantity requires|unit price requires/, "Use fewer decimal places."],
  // A reference reused for another order is the only conflict an order can
  // have; an id that is not found carries a uuid.
  [
    new RegExp(`proc_purchase_orders:(?!${UUID}$)`, "i"),
    "An order with this reference already exists. Choose another reference.",
  ],
  [
    new RegExp(`proc_purchase_orders:${UUID}`, "i"),
    "That order could not be found. Reload the page and try again.",
  ],
  [
    /submit_requires_draft/,
    "Only a draft or a rejected order can be submitted. Reload the page to see where this order stands.",
  ],
  [
    /decide_requires_submitted/,
    "This order is not waiting for approval any more. Reload the page to see where it stands.",
  ],
  [
    /cancel_not_permitted/,
    "This order can no longer be cancelled. Reload the page to see where it stands.",
  ],
  [
    /self_approval/,
    "You submitted this order, so someone else has to approve it. Ask another approver.",
  ],
  [/not_an_approver/, "You are not one of the approvers for this order."],
  [/approval_pending|approval_required/, "This order still needs another approval."],
  [/expired|approval_stale/, "The approval request expired. Submit the order again."],
  [/capability:/, "You do not have permission to do this."],
];

/** The sentence for a refusal. `error` is what a failed command threw (its
 * message is the receipt's reason); `fallback` is shown for anything unknown. */
export function orderRefusal(error: unknown, fallback: string): string {
  if (isOutcomeUnknown(error)) return UNKNOWN_SENTENCE;
  const text = error instanceof Error ? error.message : typeof error === "string" ? error : "";
  for (const [pattern, sentence] of RULES) {
    if (pattern.test(text)) return sentence;
  }
  return fallback;
}
