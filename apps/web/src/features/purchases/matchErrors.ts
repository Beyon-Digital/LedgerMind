//! Refusals from matching a bill to a purchase order, deciding a match, and
//! posting a bill whose match is waiting, said in words with what to do next.
//! The server answers with a machine reason (`billable_exceeded:<id>`); a person
//! never sees it. Anything unknown shows the caller's own sentence, never the
//! raw reason.

import { isOutcomeUnknown } from "../inventory/errors";

const UNKNOWN_SENTENCE =
  "The connection dropped, so we could not confirm whether this was recorded. Try again to find out. It will be recorded once, not twice.";

const RULES: ReadonlyArray<readonly [RegExp, string]> = [
  [
    /match_pending/,
    "This bill's match to the purchase order is waiting for a decision. An approver has to approve or reject the match before the bill can be posted.",
  ],
  [/lines_required/, "Choose an order line for at least one line of the bill."],
  [/bill_line_duplicated/, "A bill line can only be matched once."],
  [
    /po_line_duplicated|receipt_allocation_duplicated/,
    "An order line, and each receipt line under it, can be used for one bill line only. Match each order line to a single bill line.",
  ],
  [
    /bill_already_matched/,
    "This bill has already been matched to a purchase order. Reload the page to see the match.",
  ],
  [
    /bill_not_matchable/,
    "This bill can no longer be matched, because it has been posted, rejected or cancelled.",
  ],
  [
    /po_bill_party_mismatch/,
    "That order is to a different vendor than this bill. Choose one of this vendor's orders.",
  ],
  [
    /po_bill_currency_mismatch/,
    "That order is in a different currency than this bill. Choose an order in the bill's currency.",
  ],
  [
    /po_bill_book_mismatch/,
    "That order belongs to a different accounting book than this bill. Choose another order.",
  ],
  [
    /po_not_matchable/,
    "That order is not open for billing. Only an order with goods received can be matched to a bill.",
  ],
  [
    /billable_exceeded/,
    "There is not enough received and unbilled quantity on that order line. Lower the quantity on the bill, or receive the goods first.",
  ],
  [
    /receipt_allocations_required/,
    "A three-way match needs the quantity to take from at least one receipt line.",
  ],
  [/allocation_qty_invalid/, "Each receipt quantity must be more than zero."],
  [
    /receipt_line_unknown|receipt_line_foreign/,
    "One of the receipt lines cannot fund this order line any more. Reload the page and choose again.",
  ],
  [/declared_qty_invalid/, "A bill line to match needs a quantity above zero."],
  [
    /match_not_pending/,
    "This match has already been decided. Reload the page to see where it stands.",
  ],
  [/decision_invalid/, "The decision was not understood. Reload the page and try again."],
  [/proc_match_links:/, "That match could not be found. Reload the page and try again."],
  [/proc_po_lines:/, "That order line could not be found. Reload the page and try again."],
  [/proc_purchase_orders:/, "That order could not be found. Reload the page and try again."],
  [/ap_bills:/, "That bill could not be found. Reload the page and try again."],
  [/bill_line:/, "That bill line could not be found. Reload the page and try again."],
  [
    /self_approval|separation/,
    "You entered this bill, so someone else has to decide its match. Ask another approver.",
  ],
  [/capability:/, "You do not have permission to do this."],
];

/** The sentence for a refused match, decision or post. `error` is what a failed
 * command threw (its message is the receipt's reason); `fallback` is shown for
 * anything unknown. */
export function matchRefusal(error: unknown, fallback: string): string {
  if (isOutcomeUnknown(error)) return UNKNOWN_SENTENCE;
  const text = error instanceof Error ? error.message : typeof error === "string" ? error : "";
  for (const [pattern, sentence] of RULES) {
    if (pattern.test(text)) return sentence;
  }
  return fallback;
}

/** A bill post refused because its match waits for a decision says so in words;
 * any other failure keeps `fallback`, the page's own sentence. */
export function postRefusal(error: unknown, fallback: string): string {
  const text = error instanceof Error ? error.message : typeof error === "string" ? error : "";
  return /match_pending/.test(text) ? matchRefusal(error, fallback) : fallback;
}
