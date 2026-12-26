//! A list's columns: how each shows, orders and exports its value.

import { isMoneyString, scaledMoney } from "@finops/api-client";

import type { ListSort } from "../../../lib/list-views";

/** One value a row is ordered by. `null` is "nothing to order by". */
export type SortValue = string | number | bigint | null;

export interface CsvField<Row> {
  label: string;
  /** The value as the server sent it: money keeps its own text. */
  value: (row: Row) => string | number | null | undefined;
}

export interface ListColumn<Row> {
  id: string;
  /** The heading, and its name when columns are chosen. */
  label: string;
  /** `under` when a phone shows it below the row's name, without its heading. */
  cell: (row: Row, place?: "cell" | "under") => React.ReactNode;
  /** A column of figures: right aligned, tabular, never wrapped. */
  numeric?: boolean;
  /** What says which row this is. One per list, first, always shown. */
  lead?: boolean;
  /** The row's own controls: its heading is for screen readers only, it cannot
   * be hidden and it is never exported. */
  controls?: boolean;
  /** Off until the person asks for it. */
  defaultHidden?: boolean;
  /** Where a phone puts it: under the lead (the default), at the row's end, or
   * nowhere because the lead already says it there. */
  phone?: "under" | "end" | "lead";
  /** What the column orders by; without it the heading does not sort. "server"
   * when the list is asked for in that order, so its rows arrive sorted. */
  sortBy?: "server" | ((row: Row) => SortValue | readonly SortValue[]);
  /** What it exports. Not given, it is not exported. */
  csv?: ReadonlyArray<CsvField<Row>>;
}

/** Amounts order within their currency: 10 of one is not more than 9 of another. */
export function moneyOrder(
  amount: string | null | undefined,
  currency: string | null | undefined,
): readonly SortValue[] {
  return isMoneyString(amount ?? "") ? [currency ?? "", scaledMoney(amount)] : [null];
}

const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });

function compare(a: SortValue, b: SortValue): number {
  if (typeof a === "string" && typeof b === "string") return collator.compare(a, b);
  return a === b ? 0 : a! < b! ? -1 : 1;
}

const asList = (value: SortValue | readonly SortValue[]): readonly SortValue[] =>
  Array.isArray(value) ? (value as readonly SortValue[]) : [value as SortValue];

/** The rows in the chosen order. Rows with nothing to order by go last either
 * way, and equal rows keep the server's order. */
export function sortRows<Row>(
  rows: readonly Row[],
  columns: ReadonlyArray<ListColumn<Row>>,
  sort: ListSort | null,
): Row[] {
  const by = sort ? columns.find((column) => column.id === sort.column)?.sortBy : undefined;
  if (!sort || !by || by === "server") return [...rows];
  const flip = sort.direction === "ascending" ? 1 : -1;
  return rows
    .map((row) => ({ row, key: asList(by(row)) }))
    .sort((a, b) => {
      if (a.key[0] == null) return b.key[0] == null ? 0 : 1;
      if (b.key[0] == null) return -1;
      for (let i = 0; i < a.key.length; i += 1) {
        const order = compare(a.key[i] ?? "", b.key[i] ?? "");
        if (order !== 0) return flip * order;
      }
      return 0;
    })
    .map(({ row }) => row);
}
