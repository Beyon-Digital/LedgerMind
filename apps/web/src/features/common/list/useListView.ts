//! How a list is looked at: its order, its columns and the views the person
//! saved. Columns and views are remembered per workspace on this device.

import { useCallback, useEffect, useMemo, useState } from "react";
import { hashKey, type QueryKey } from "@tanstack/react-query";

import {
  readList,
  writeList,
  type ListSort,
  type RememberedList,
  type SavedView,
} from "../../../lib/list-views";
import { useActiveTenant } from "../../../lib/ui-hooks";
import { sortRows, type ListColumn } from "./columns";

export interface ListViewState<Row> {
  columns: ReadonlyArray<ListColumn<Row>>;
  /** The columns on screen, in their order. */
  visible: ReadonlyArray<ListColumn<Row>>;
  hidden: readonly string[];
  setHidden: (hidden: string[]) => void;
  sort: ListSort | null;
  setSort: (sort: ListSort | null) => void;
  views: readonly SavedView[];
  /** The saved view that is exactly what is on screen now. */
  current: string | null;
  apply: (view: SavedView) => void;
  /** Save what is on screen; the same name replaces the view. */
  save: (name: string) => void;
  remove: (name: string) => void;
}

const same = (a: Record<string, string>, b: Record<string, string>): boolean =>
  [...new Set([...Object.keys(a), ...Object.keys(b)])].every(
    (key) => (a[key] ?? "") === (b[key] ?? ""),
  );
const sameSet = (a: readonly string[], b: readonly string[]): boolean =>
  a.length === b.length && a.every((id) => b.includes(id));

export type ListOrderState = readonly [ListSort | null, (sort: ListSort | null) => void];

export const useListOrder = (): ListOrderState => useState<ListSort | null>(null);

/** Keeps the rows on screen while the same list is asked for in another order,
 * the last part of its key. Any other change starts empty. */
export const keepWhileSorting =
  (key: QueryKey) =>
  <Data>(data: Data | undefined, query?: { queryKey: QueryKey }): Data | undefined =>
    query && hashKey(query.queryKey.slice(0, -1)) === hashKey(key.slice(0, -1)) ? data : undefined;

export function useListView<Row>({
  list,
  columns,
  filters = {},
  onFilters,
  order,
}: {
  /** The list's own name in storage. */
  list: string;
  columns: ReadonlyArray<ListColumn<Row>>;
  /** The filters and search on screen; empty text is "not set". */
  filters?: Record<string, string>;
  onFilters?: (filters: Record<string, string>) => void;
  /** `useListOrder()`, for a list whose columns need its own rows. */
  order?: ListOrderState;
}): ListViewState<Row> {
  const tenant = useActiveTenant();
  const [remembered, setRemembered] = useState<RememberedList>(() => readList(tenant, list));
  const own = useListOrder();
  const [sort, setSort] = order ?? own;
  const hidden =
    remembered.hidden ??
    columns.filter((column) => column.defaultHidden).map((column) => column.id);
  const visible = columns.filter(
    (column) => column.lead || column.controls || !hidden.includes(column.id),
  );

  const remember = (next: RememberedList) => {
    setRemembered(next);
    writeList(tenant, list, next);
  };
  const current =
    remembered.views.find(
      (view) =>
        same(view.filters, filters) &&
        sameSet(view.hidden, hidden) &&
        view.sort?.column === sort?.column &&
        view.sort?.direction === sort?.direction,
    )?.name ?? null;

  return {
    columns,
    visible,
    hidden,
    setHidden: (next) => remember({ ...remembered, hidden: next }),
    sort,
    setSort,
    views: remembered.views,
    current,
    apply: (view) => {
      remember({ ...remembered, hidden: view.hidden });
      setSort(view.sort);
      onFilters?.(view.filters);
    },
    save: (name) => {
      const kept = Object.fromEntries(Object.entries(filters).filter(([, value]) => value));
      const view: SavedView = { name, filters: kept, sort, hidden: [...hidden] };
      remember({
        ...remembered,
        views: [...remembered.views.filter((other) => other.name !== name), view],
      });
    },
    remove: (name) =>
      remember({ ...remembered, views: remembered.views.filter((view) => view.name !== name) }),
  };
}

/** The most rows a chosen order reaches for. */
export const SORT_LIMIT = 1000;

export interface PagedRows {
  hasNextPage: boolean;
  isFetchingNextPage: boolean;
  isError: boolean;
  fetchNextPage: () => unknown;
}

/** The rows in the order chosen. A column the server orders by needs nothing
 * more. For any other, an order only means something over the whole list, so
 * choosing one loads the rest first, up to `SORT_LIMIT` rows. */
export function useSortedRows<Row>(
  view: ListViewState<Row>,
  rows: readonly Row[],
  list: PagedRows,
): {
  rows: Row[];
  /** The rest is being loaded so the order can be trusted. */
  loadingAll: boolean;
  /** The list is longer than an order reaches. */
  partial: boolean;
} {
  const { sort, columns } = view;
  const { hasNextPage, isFetchingNextPage, isError, fetchNextPage } = list;
  const here =
    sort !== null && columns.find((column) => column.id === sort.column)?.sortBy !== "server";
  const wantsMore = here && hasNextPage && !isError && rows.length < SORT_LIMIT;
  const next = useCallback(() => void fetchNextPage(), [fetchNextPage]);
  useEffect(() => {
    if (wantsMore && !isFetchingNextPage) next();
  }, [wantsMore, isFetchingNextPage, next]);
  const sorted = useMemo(() => sortRows(rows, columns, sort), [rows, columns, sort]);
  return {
    rows: sorted,
    loadingAll: wantsMore,
    partial: here && hasNextPage && !wantsMore,
  };
}
