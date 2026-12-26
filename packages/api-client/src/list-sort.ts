//! Ordering a paged list on the server. Pass `sortParams(...)` beside the list's
//! other parameters; the page, its cursor and its rows keep their shape. Without
//! a sort a list keeps its own order, newest first.
//!
//! A cursor belongs to the order it was made for: start again without one when
//! the sort changes. Rows with nothing to order by come last either way, money
//! is ordered by currency and then amount, and digits count by value.

/** `commercial/list_with_status`. */
export const DOCUMENT_SORTS = [
  "contact",
  "number",
  "issued",
  "due",
  "created",
  "status",
  "total",
  "amount",
] as const;
export type DocumentSort = (typeof DOCUMENT_SORTS)[number];

/** `expenses/list_claims`. */
export const CLAIM_SORTS = [
  "claimant",
  "reference",
  "date",
  "status",
  "amount",
  "created",
] as const;
export type ClaimSort = (typeof CLAIM_SORTS)[number];

/** `banking/review_queue`. */
export const BANK_LINE_SORTS = ["line", "date", "account", "amount"] as const;
export type BankLineSort = (typeof BANK_LINE_SORTS)[number];

export interface ListOrder<Column extends string> {
  column: Column;
  direction: "ascending" | "descending";
}

export interface SortParams {
  sort?: string;
  direction?: "asc" | "desc";
}

/** The query parameters for an order. A column the server does not sort by gives
 * none, so the list keeps its own order. */
export function sortParams<Column extends string>(
  columns: readonly Column[],
  order: ListOrder<string> | null | undefined,
): SortParams {
  if (!order || !(columns as readonly string[]).includes(order.column))
    return {};
  return {
    sort: order.column,
    direction: order.direction === "descending" ? "desc" : "asc",
  };
}
