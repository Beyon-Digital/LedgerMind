//! Refusals from the stock commands, said in words with what to do next. The
//! server answers with a machine reason (`warehouse_has_stock`); a person never
//! sees it. Each rule matches the reason text and gives one sentence; anything
//! unknown falls back to the caller's own sentence, never the raw reason.

import { formatQty, parseDec } from "./decimal";

/** A movement command whose outcome could not be learned: the connection
 * dropped, the same-key retry failed and the server's record of the command
 * could not be read. The command may or may not have been recorded. */
export class OutcomeUnknownError extends Error {
  constructor(cause: unknown) {
    super("outcome_unknown", { cause });
    this.name = "OutcomeUnknownError";
  }
}

export function isOutcomeUnknown(error: unknown): boolean {
  return error instanceof OutcomeUnknownError;
}

const UNKNOWN_SENTENCE =
  "The connection dropped, so we could not confirm whether this was recorded. Submit again to find out. It will be recorded once, not twice.";

const UUID = [8, 4, 4, 4, 12].map((n) => `[0-9a-f]{${n}}`).join("-");

type Sentence = string | ((match: RegExpExecArray) => string);

/** A quantity the server wrote into a reason, as a person reads it: no
 * trailing zeros. Unreadable text is left out rather than shown raw. */
function quantity(raw: string | undefined): string | null {
  const parsed = raw ? parseDec(raw, 12) : null;
  return parsed ? formatQty(parsed) : null;
}

const RULES: ReadonlyArray<readonly [RegExp, Sentence]> = [
  [
    /warehouse_has_stock/,
    "This warehouse still holds stock. Move it to another warehouse or write it off, then deactivate the warehouse.",
  ],
  [
    /warehouse_has_transit/,
    "A transfer from or to this warehouse is still in transit. Receive it or cancel it first.",
  ],
  [
    /warehouse_code_inactive/,
    "A warehouse with this code was deactivated, and a deactivated warehouse keeps its code. Choose another code.",
  ],
  [/warehouse_inactive/, "This warehouse is inactive, so it cannot take new stock or locations."],
  // A warehouse code reused for a different name is the only conflict a
  // warehouse can have; an id that is not found carries a uuid.
  [
    new RegExp(`inv_warehouses:(?!${UUID}$)`, "i"),
    "A warehouse with this code already exists under a different name. Choose another code.",
  ],
  [
    new RegExp(`inv_warehouses:${UUID}`, "i"),
    "That warehouse could not be found. Reload the page and try again.",
  ],
  [/inv_items:/, "That item could not be found. Reload the page and try again."],
  [/inv_locations:/, "That location could not be found. Reload the page and try again."],
  [/inv_transfers:/, "That transfer could not be found. Reload the page and try again."],
  [/location_inactive/, "That location is inactive, so it cannot take stock. Choose another."],
  [/location_warehouse_mismatch/, "That location belongs to a different warehouse. Choose again."],
  [/item_inactive|item_lifecycle_terminal/, "This item is inactive, so its stock cannot change."],
  [
    /stale_count/,
    "The stock changed after you opened this count. The balance has been reloaded. Check the difference and submit again.",
  ],
  [
    /insufficient_available:.*have=([\d.]+):need=([\d.]+)/,
    (m) => {
      const have = quantity(m[1]);
      return have
        ? `Only ${have} is available, because the rest is reserved or not there. Lower the quantity, or release a reservation first.`
        : "Not enough stock is available. Lower the quantity, or release a reservation first.";
    },
  ],
  [
    /insufficient_physical:.*have=([\d.]+):need=([\d.]+)/,
    (m) => {
      const have = quantity(m[1]);
      return have
        ? `Only ${have} is on hand. Lower the quantity.`
        : "There is not enough stock on hand. Lower the quantity.";
    },
  ],
  [
    /insufficient_value/,
    "That would take the stock's value below zero. Write off quantity instead, or lower the amount.",
  ],
  [
    /receive_exceeds_in_transit:.*in_transit=([\d.]+)/,
    (m) => {
      const left = quantity(m[1]);
      return left
        ? `Only ${left} is still in transit. Receive that much or less.`
        : "That is more than is still in transit. Receive less.";
    },
  ],
  [
    /transfer_not_in_transit/,
    "This transfer is no longer in transit, so it cannot be received or cancelled. Reload the page.",
  ],
  [/transfer_nothing_in_transit/, "Nothing is left in transit for this transfer."],
  [
    /transfer_same_location/,
    "Stock cannot move to the place it is already in. Choose another warehouse or location.",
  ],
  [
    /backdated_before_issue:(\d{4}-\d{2}-\d{2}):(\d{4}-\d{2}-\d{2})/,
    (m) =>
      `Stock already went out on ${m[2]}, so nothing can be dated before that. Use ${m[2]} or a later date.`,
  ],
  [
    /costing_policy_missing/,
    "Choose how stock is valued before it moves. You can do that on the Warehouses page.",
  ],
  [
    /period:[0-9a-f-]+:state=|fiscal_period_missing|covering_period_missing/,
    "That date is not in an open accounting period. Choose a date in an open period.",
  ],
  [/qty_not_positive/, "Enter a quantity above zero."],
  [
    /qty_not_exact_in_base_uom|qty_delta_scale|decimal_scale_exceeded/,
    "Use a number with fewer decimal places.",
  ],
  [/qty_delta_zero/, "The count matches the balance, so there is nothing to post."],
  [/value_delta_zero/, "Enter an amount other than zero."],
  [/unit_cost_negative/, "The unit cost cannot be negative."],
  [/unit_cost_scale|value_delta_scale/, "Use at most four decimal places for money."],
  [/reason_empty|reason_too_long|reason_invalid/, "Say why in a few words, up to 200 characters."],
  [/code_empty/, "Enter a code."],
  [/name_empty/, "Enter a name."],
  [/costing_method:/, "That costing method is not available yet. Choose weighted average."],
  [/stock_sku_mismatch/, "The stock item's code must be the same as the item's code."],
  [/stock_already_linked/, "That stock item is already linked to another item."],
  [/service_cannot_have_stock/, "A service cannot be tracked in stock."],
  [/version_conflict/, "Someone changed this record. Reload it and try again."],
  [
    /inv_replenishment_rules:/,
    "This reorder rule changed or is gone. Reload the page and try again.",
  ],
  [
    /reorder_point_invalid/,
    "The reorder point must be zero or more, with at most eight decimal places.",
  ],
  [
    /reorder_qty_invalid/,
    "The reorder quantity must be above zero, with at most eight decimal places.",
  ],
  [/lead_time_invalid/, "The lead time must be whole days from 0 to 365."],
  [/party_not_vendor/, "That party is not a vendor. Choose a vendor."],
  [/party_inactive/, "That vendor is inactive. Choose another."],
  [/parties:/, "That vendor could not be found. Reload the page and try again."],
  [/base_uom_empty/, "Enter the unit the stock is counted in, for example EA or KG."],
  [
    /account_inactive|chart_of_accounts:|account_missing/,
    "One of the accounts is not available. Choose another.",
  ],
  [/capability:/, "You do not have permission to do this."],
];

/** The sentence for a refusal. `error` is what a failed command threw (its
 * message is the receipt's reason); `fallback` is shown for anything unknown. */
export function refusalSentence(error: unknown, fallback: string): string {
  if (isOutcomeUnknown(error)) return UNKNOWN_SENTENCE;
  const text = error instanceof Error ? error.message : typeof error === "string" ? error : "";
  for (const [pattern, sentence] of RULES) {
    const match = pattern.exec(text);
    if (match) return typeof sentence === "string" ? sentence : sentence(match);
  }
  return fallback;
}

/** True when the refusal is a count that no longer matches the balance, so a
 * screen can reload the balance it read. */
export function isStaleCount(error: unknown): boolean {
  return error instanceof Error && /stale_count/.test(error.message);
}

/** True when the refusal is that the stock asked for is not all available
 * (some of it is reserved), so a screen can word it for its own action. */
export function isUnavailable(error: unknown): boolean {
  return error instanceof Error && /insufficient_available/.test(error.message);
}
