//! Refusals from the sales commands, said in words with what to do next. The
//! server answers with a machine reason (`confirm_requires_draft:CONFIRMED`); a
//! person never sees it. Each rule matches the reason text and gives one
//! sentence; anything unknown falls back to the stock rules and then to the
//! caller's own sentence, never the raw reason.

import { formatQty, parseDec } from "../inventory/decimal";
import { isOutcomeUnknown, refusalSentence } from "../inventory/errors";

/** Shown when a command's outcome could not be learned (the connection dropped
 * and the server's record could not be read). The same key makes the next
 * attempt record it once. */
const UNKNOWN_SENTENCE =
  "The connection dropped, so we could not confirm whether this was recorded. Try again to find out. It will be recorded once, not twice.";

const UUID = [8, 4, 4, 4, 12].map((n) => `[0-9a-f]{${n}}`).join("-");

type Sentence = string | ((match: RegExpExecArray) => string);

/** A quantity the server wrote into a reason, as a person reads it. */
function quantityIn(raw: string | undefined): string {
  const parsed = raw ? parseDec(raw, 12) : null;
  return parsed ? formatQty(parsed) : "";
}

const RULES: ReadonlyArray<readonly [RegExp, Sentence]> = [
  [/lines_required/, "Add at least one line."],
  [/too_many_lines/, "An order can have at most 500 lines."],
  [/party_not_customer/, "That party is not set up as a customer. Choose another customer."],
  [/party_inactive/, "That customer is inactive. Choose another customer."],
  [/warehouse_required_to_reserve/, "Choose the warehouse the stock is reserved at."],
  [/warehouse_inactive/, "That warehouse is inactive. Choose another."],
  [
    /order_currency_not_functional:([A-Z]{3}):([A-Z]{3})/,
    (m) => `Orders are in ${m[2]}, the currency the books are kept in. ${m[1]} is not available.`,
  ],
  [/description_invalid:(\d+)/, (m) => `Line ${m[1]} needs a description of 1 to 512 characters.`],
  [/qty_not_positive:(\d+)/, (m) => `Line ${m[1]} needs a quantity above zero.`],
  [
    /catalog_item_inactive:(\d+)/,
    (m) => `The item on line ${m[1]} is inactive. Choose another item.`,
  ],
  [
    /discount_percent_invalid|discount_overflow/,
    "A discount is 0 to 100 percent, up to 6 decimal places.",
  ],
  [/total_overflow/, "That order total is too large."],
  [/order_ref_invalid/, "Your reference can be up to 127 characters."],
  [/memo_invalid/, "The note can be up to 1,024 characters."],
  [
    /uom_not_convertible:(\d+)/,
    (m) => `Line ${m[1]} uses a unit its item cannot be converted from. Use the item's own unit.`,
  ],
  [
    /qty_not_exact_in_base_uom:(\d+)/,
    (m) => `Line ${m[1]} comes to a part of a unit the item is counted in. Change the quantity.`,
  ],
  [
    /update_requires_draft/,
    "Only a draft can be changed. Reload the page to see where this order stands.",
  ],
  [
    /confirm_requires_draft/,
    "Only a draft can be confirmed. Reload the page to see where this order stands.",
  ],
  [
    /cancel_after_delivery/,
    "The customer holds goods from this order, so it cannot be cancelled. Close it short instead.",
  ],
  [
    /cancel_not_allowed/,
    "This order can no longer be cancelled. Reload the page to see where it stands.",
  ],
  [
    /close_requires_delivery/,
    "Only an order with something delivered can be closed. Cancel it instead, or reload the page.",
  ],
  [
    /reservation_overallocate/,
    "There is not enough unreserved stock at that warehouse to hold this order. Confirm without reserving, choose another warehouse, or bring in more stock.",
  ],
  [
    /insufficient_available:.*have=([\d.]+):need=/,
    (m) =>
      `Only ${quantityIn(m[1])} is available there, because the rest is reserved for other orders. Deliver less, or deliver from another warehouse.`,
  ],
  [
    /insufficient_physical:.*have=([\d.]+):need=/,
    (m) =>
      `Only ${quantityIn(m[1])} is on hand there. Deliver less, or deliver from another warehouse.`,
  ],
  [
    /reservation_location_mismatch:(\d+)/,
    (m) =>
      `The stock for line ${m[1]} is reserved at a different place than you are delivering from. Choose what happens to the reservation.`,
  ],
  [
    /order_not_deliverable/,
    "This order is not open for deliveries. Reload the page to see where it stands.",
  ],
  [
    /order_not_returnable/,
    "Nothing can be returned on this order now. Reload the page to see where it stands.",
  ],
  [
    /delivery_exceeds_outstanding:(\d+):([\d.]+):/,
    (m) => `Line ${m[1]} has only ${quantityIn(m[2])} left to deliver. Deliver less.`,
  ],
  [
    /delivery_exceeds_invoiced:(\d+):([\d.]+):/,
    (m) => `Line ${m[1]} has only ${quantityIn(m[2])} left to deliver. Deliver less.`,
  ],
  [
    /return_exceeds_delivered:(\d+):([\d.]+):/,
    (m) => `Line ${m[1]} has only ${quantityIn(m[2])} left to bring back. Return less.`,
  ],
  [
    /sales_line_duplicated|delivery_line_duplicated|fulfil_line_duplicated/,
    "Each line can appear only once.",
  ],
  [
    /location_not_for_plain_line:(\d+)/,
    (m) => `Line ${m[1]} is not tracked in stock, so it has no location.`,
  ],
  [/delivery_is_a_return/, "A return cannot be returned. Record a new delivery instead."],
  [/delivery_ref_invalid/, "Your reference can be up to 127 characters."],
  [/book_mismatch/, "This belongs to a different accounting book. Reload the page and try again."],
  [
    /nothing_to_invoice/,
    "Everything delivered has been invoiced already. Deliver more, or discard a draft invoice to bill it again.",
  ],
  [/order_not_invoiceable/, "Confirm the order before invoicing it."],
  [/warehouse_required/, "Choose the warehouse to deliver from."],
  [/delivery_date_required/, "Enter the delivery date."],
  [
    /stock_lines_require_delivery/,
    "Enter a quantity for at least one line. An invoice with stock on it is fulfilled by delivering it.",
  ],
  [/document_has_no_stock_lines/, "This invoice has no goods tracked in stock to deliver."],
  [
    /fulfillment_terminal/,
    "This invoice is already fully delivered. Reload the page to see where it stands.",
  ],
  [
    /fulfillment_missing|fulfillment:/,
    "This invoice's delivery changed while you were working. Reload the page and try again.",
  ],
  [
    /fulfillment_state_mismatch/,
    "The delivery state moved while you were working. Reload the page and try again.",
  ],
  [/document_not_issued/, "Only an issued invoice can be delivered."],
  [
    /capability:inventory:issue/,
    "You do not have permission to take stock out. Ask someone who can post stock movements.",
  ],
  // A reference reused on one order is the only conflict a sales order or a
  // delivery can have; an id that is not found carries a uuid.
  [
    new RegExp(`sales_orders:(?!${UUID}$)`, "i"),
    "An order with this reference already exists for this customer. Choose another reference.",
  ],
  [
    new RegExp(`sales_deliveries:(?!${UUID}$)`, "i"),
    "A document with this reference already exists. Choose another reference.",
  ],
  [
    new RegExp(`sales_orders:${UUID}`, "i"),
    "That order could not be found, or it changed since you opened it. Reload the page and try again.",
  ],
  [
    new RegExp(`sales_deliveries:${UUID}`, "i"),
    "That delivery could not be found. Reload the page and try again.",
  ],
  [
    /sales_order_lines:|sales_delivery_lines:|commercial_lines_v2:/,
    "One of the lines could not be found. Reload the page and try again.",
  ],
  [/parties:/, "That customer could not be found. Reload the page and try again."],
  [/catalog_items:/, "One of the items could not be found. Reload the page and try again."],
  [/books:/, "The accounting book could not be found. Reload the page and try again."],
  [
    /commercial_headers_v2:|document:/,
    "That invoice could not be found. Reload the page and try again.",
  ],
];

/** The sentence for a refused sales command. `error` is what a failed command
 * threw (its message is the receipt's reason); `fallback` is shown for anything
 * unknown. The sales rules come first, then the stock rules. */
export function salesRefusal(error: unknown, fallback: string): string {
  if (isOutcomeUnknown(error)) return UNKNOWN_SENTENCE;
  const text = error instanceof Error ? error.message : typeof error === "string" ? error : "";
  for (const [pattern, sentence] of RULES) {
    const match = pattern.exec(text);
    if (match) return typeof sentence === "string" ? sentence : sentence(match);
  }
  return refusalSentence(error, fallback);
}

/** True when a delivery was refused because a line's stock is reserved at another
 * place, so the form can offer the two ways out. */
export function isReservationMismatch(error: unknown): boolean {
  return error instanceof Error && /reservation_location_mismatch/.test(error.message);
}
