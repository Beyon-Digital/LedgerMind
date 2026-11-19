//! Refusals from the stock commands, said in words with what to do next. The
//! server answers with a machine reason (`warehouse_has_stock`); a person never
//! sees it. Each rule matches the reason text and gives one sentence; anything
//! unknown falls back to the caller's own sentence, never the raw reason.

const UUID = [8, 4, 4, 4, 12].map((n) => `[0-9a-f]{${n}}`).join("-");

const RULES: ReadonlyArray<readonly [RegExp, string]> = [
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
  [/code_empty/, "Enter a code."],
  [/name_empty/, "Enter a name."],
  [/costing_method:/, "That costing method is not available yet. Choose weighted average."],
  [/stock_sku_mismatch/, "The stock item's code must be the same as the item's code."],
  [/stock_already_linked/, "That stock item is already linked to another item."],
  [/service_cannot_have_stock/, "A service cannot be tracked in stock."],
  [/version_conflict/, "Someone changed this record. Reload it and try again."],
  [/base_uom_empty/, "Enter the unit the stock is counted in, for example EA or KG."],
  [/account_inactive|chart_of_accounts:/, "One of the accounts is not available. Choose another."],
  [/capability:/, "You do not have permission to do this."],
];

/** The sentence for a refusal. `error` is what a failed command threw (its
 * message is the receipt's reason); `fallback` is shown for anything unknown. */
export function refusalSentence(error: unknown, fallback: string): string {
  const text = error instanceof Error ? error.message : typeof error === "string" ? error : "";
  return RULES.find(([pattern]) => pattern.test(text))?.[1] ?? fallback;
}
