//! The order of a paged list, worked out by the server over every page. The
//! order is part of the list's key, so a new one starts again from the first
//! page: a cursor belongs to the order it was made for.

import { useState } from "react";
import {
  sortParams,
  type ListOrder,
  type SortParams,
} from "@finops/api-client";
import type { TableSort } from "@finops/ui-native";

export interface OrderChoice<Column extends string> {
  label: string;
  order: ListOrder<Column> | null;
}

export interface ListOrdering<Column extends string> {
  order: ListOrder<Column> | null;
  choices: readonly OrderChoice<Column>[];
  choose: (order: ListOrder<Column> | null) => void;
  /** Send beside the list's other parameters, and put in its key. */
  params: SortParams;
  /** What a table's column heading needs to sort by it. */
  heading: (column: Column) => { sort: TableSort; onSort: () => void };
}

export function useListOrder<Column extends string>(
  columns: readonly Column[],
  choices: readonly OrderChoice<Column>[],
): ListOrdering<Column> {
  const [order, choose] = useState<ListOrder<Column> | null>(null);
  return {
    order,
    choices,
    choose,
    params: sortParams(columns, order),
    // Up, then down, then the list's own order again.
    heading: (column) => ({
      sort: order?.column === column ? order.direction : "none",
      onSort: () =>
        choose(
          order?.column !== column
            ? { column, direction: "ascending" }
            : order.direction === "ascending"
              ? { column, direction: "descending" }
              : null,
        ),
    }),
  };
}

const up = <C extends string>(column: C): ListOrder<C> => ({
  column,
  direction: "ascending",
});
const down = <C extends string>(column: C): ListOrder<C> => ({
  column,
  direction: "descending",
});

export const documentOrders = (who: "Customer" | "Vendor") =>
  [
    { label: "Newest first", order: null },
    { label: "Due soonest", order: up("due") },
    { label: "Highest amount", order: down("total") },
    { label: `${who}, A to Z`, order: up("contact") },
    { label: "By status", order: up("status") },
  ] as const;

export const CLAIM_ORDERS = [
  { label: "Newest first", order: null },
  { label: "Oldest report first", order: up("date") },
  { label: "Highest amount", order: down("amount") },
  { label: "Claimant, A to Z", order: up("claimant") },
  { label: "By status", order: up("status") },
] as const;

export const BANK_LINE_ORDERS = [
  { label: "Usual order", order: null },
  { label: "Oldest first", order: up("date") },
  { label: "Newest first", order: down("date") },
  { label: "Highest amount", order: down("amount") },
  { label: "Description, A to Z", order: up("line") },
  { label: "By account", order: up("account") },
] as const;
