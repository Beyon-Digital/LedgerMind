//! Refusals from the purchase order commands, said in words with what to do
//! next. The server answers with a machine reason (`submit_requires_draft:APPROVED`);
//! a person never sees it. Each rule matches the reason text and gives one
//! sentence; anything unknown falls back to the caller's own sentence, never the
//! raw reason.

import { isOutcomeUnknown, refusalSentence } from "../inventory/errors";
import { formatQty, parseDec } from "../inventory/decimal";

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

type Sentence = string | ((match: RegExpExecArray) => string);

/** A quantity the server wrote into a reason, as a person reads it. */
function quantityIn(raw: string | undefined): string | null {
  const parsed = raw ? parseDec(raw, 12) : null;
  return parsed ? formatQty(parsed) : null;
}

/** What receiving, returning and putting goods into stock can be refused for. */
const RECEIPT_RULES: ReadonlyArray<readonly [RegExp, Sentence]> = [
  [
    /po_line_account_required:(\d+)/,
    (m) =>
      `Line ${m[1]} of this document has no account to book it to. Add an account to that line of the order, then record it again.`,
  ],
  [
    /grni_role_unmapped/,
    "There is no goods received not invoiced account. Choose one in the form, or set one under account roles.",
  ],
  [
    /stock_adjustment_role_unmapped/,
    "There is no stock adjustment account. Choose one in the form, or set one under account roles.",
  ],
  [/warehouse_required/, "Choose the warehouse the stock goes into."],
  [
    /po_not_receivable/,
    "This order is not open for receipts or returns. Reload the page to see where it stands.",
  ],
  [/quantity_nonpositive/, "Enter a quantity above zero for every line."],
  [/duplicate_po_line/, "Each order line can appear only once."],
  [
    /return_exceeds:(?:-?[\d.]+):/,
    "That is more than can be returned. Billed goods are corrected on the bill, not returned here.",
  ],
  [/service_not_returnable/, "A service cannot be returned."],
  [/receipt_ref_invalid/, "Enter the reference, up to 127 characters."],
  [
    /receipt_not_processed:/,
    "A receipt on this order is not in stock yet, so there is nothing to take back. Put it into stock first, then return the goods.",
  ],
  [
    /po_currency_not_functional:([A-Z]{3}):([A-Z]{3})/,
    (m) =>
      `This order is in ${m[1]} but the books are kept in ${m[2]}, and goods can only be booked in ${m[2]}. Receiving and returning are not available for it.`,
  ],
  [
    /book_mismatch/,
    "This order belongs to a different accounting book. Reload the page and try again.",
  ],
  [
    /receipt_line_unbound|receipt_line_foreign|receipt_line_duplicated|receipt_not_posted|receipt_not_stockable|receipt_not_a_return/,
    "This document can no longer be put into stock. Reload the page to see where it stands.",
  ],
  [/proc_po_lines:/, "One of the order lines could not be found. Reload the page and try again."],
  [/proc_receipts:/, "That receipt could not be found. Reload the page and try again."],
  [/books:/, "The accounting book could not be found. Reload the page and try again."],
  [
    /insufficient_available:.*have=([\d.]+):need=([\d.]+)/,
    (m) => {
      const have = quantityIn(m[1]);
      return have
        ? `Only ${have} is in stock to send back, because the rest was used, written off or is reserved. Return less.`
        : "There is not enough stock to send back. Return less.";
    },
  ],
];

/** The sentence for a refused receipt, return or put-into-stock. Receipt rules
 * come first, then the order rules, then the stock rules; anything unknown
 * shows `fallback`, never the raw reason. */
export function receiptRefusal(error: unknown, fallback: string): string {
  if (isOutcomeUnknown(error)) return UNKNOWN_SENTENCE;
  const text = error instanceof Error ? error.message : typeof error === "string" ? error : "";
  for (const [pattern, sentence] of RECEIPT_RULES) {
    const match = pattern.exec(text);
    if (match) return typeof sentence === "string" ? sentence : sentence(match);
  }
  const order = orderRefusal(error, "");
  if (order) return order;
  return refusalSentence(error, fallback);
}
