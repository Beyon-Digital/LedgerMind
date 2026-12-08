//! The stock item list: SKU, name, on hand, reserved, unit and stock value,
//! with a debounced name/SKU search and cursor paging. Replaces pasting an
//! item id to find anything.

import { useState } from "react";
import { keepPreviousData, useInfiniteQuery } from "@tanstack/react-query";

import {
  Badge,
  Button,
  EmptyState,
  IconChip,
  InlineError,
  Input,
  SectionTitle,
  Skeleton,
} from "@finops/ui/primitives";

import { Link } from "../../lib/router";
import { queryError } from "../../lib/ui-hooks";
import { listStockItems, suiteKeys, type StockItem } from "../suite/api";
import { titleCase } from "../workbench/helpers";
import { QTY_SCALE, parseDec, sign } from "./decimal";
import { ITEM_PAGE_SIZE, useDebouncedValue } from "./items";
import { useBaseCurrency } from "../../lib/base-currency";
import { formatAmount } from "@finops/api-client";

export function itemPath(itemId: string): string {
  return `/app/tools/inventory/items/${itemId}`;
}

const HEAD = "h-10 border-b border-border px-3 text-sm font-medium text-text-2";
const CELL = "h-11 border-b border-border px-3 text-sm text-text";

function ItemRow({ item }: { item: StockItem }): React.JSX.Element {
  const base = useBaseCurrency();
  const held = parseDec(item.qty_on_hand, QTY_SCALE, true);
  const out = held != null && sign(held) <= 0;
  return (
    <tr className="hover:bg-surface-2">
      <td className={CELL}>{item.sku}</td>
      <td className={CELL}>
        <span className="flex items-center gap-3">
          {/* Nothing on hand reads differently; the On hand column says the figure. */}
          <IconChip icon={out ? "warning" : "package"} size="sm" tone={out ? "muted" : "accent"} />
          <span>
            <Link href={itemPath(item.item_id)} className="font-medium text-text hover:underline">
              {item.name}
            </Link>
            {item.lifecycle !== "ACTIVE" ? (
              <Badge className="ml-2">{titleCase(item.lifecycle)}</Badge>
            ) : null}
          </span>
        </span>
      </td>
      <td className={`${CELL} text-right tabular-nums`}>{item.qty_on_hand}</td>
      <td className={`${CELL} text-right tabular-nums`}>{item.qty_reserved}</td>
      <td className={CELL}>{item.base_uom}</td>
      <td className={`${CELL} text-right whitespace-nowrap tabular-nums`}>
        {formatAmount(item.stock_value, base)}
      </td>
    </tr>
  );
}

export function ItemsList(): React.JSX.Element {
  const [search, setSearch] = useState("");
  const q = useDebouncedValue(search.trim());
  const query = useInfiniteQuery({
    queryKey: [...suiteKeys.items(q), "paged"],
    initialPageParam: undefined as string | undefined,
    placeholderData: keepPreviousData,
    queryFn: ({ pageParam, signal }) =>
      listStockItems({ q: q || undefined, limit: ITEM_PAGE_SIZE, cursor: pageParam }, { signal }),
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const rows = query.data?.pages.flatMap((page) => page.items) ?? [];

  return (
    <section aria-labelledby="stock-items-heading" className="flex flex-col gap-4">
      <SectionTitle id="stock-items-heading" icon="package">
        Items
      </SectionTitle>
      <Input
        type="search"
        aria-label="Search items by name or SKU"
        placeholder="Search by name or SKU"
        value={search}
        onChange={(e) => setSearch(e.currentTarget.value)}
        className="max-w-sm"
      />
      {query.isPending ? (
        <div role="status" aria-label="Loading items" className="flex flex-col gap-2">
          <Skeleton className="h-11 w-full" />
          <Skeleton className="h-11 w-full" />
          <Skeleton className="h-11 w-full" />
        </div>
      ) : query.isError && rows.length === 0 ? (
        <InlineError
          message={`Couldn’t load items. ${queryError(query.error)}`}
          action={
            <Button size="compact" onClick={() => void query.refetch()}>
              Try again
            </Button>
          }
        />
      ) : rows.length === 0 ? (
        <EmptyState
          icon={q ? "search" : "inventory"}
          message={q ? `No items match “${q}”.` : "No stock items yet."}
          action={q ? <Button onClick={() => setSearch("")}>Clear search</Button> : undefined}
        />
      ) : (
        <>
          <div className="overflow-x-auto">
            <table className="w-full min-w-xl border-collapse text-left">
              <thead>
                <tr>
                  <th scope="col" className={HEAD}>
                    SKU
                  </th>
                  <th scope="col" className={HEAD}>
                    Name
                  </th>
                  <th scope="col" className={`${HEAD} text-right`}>
                    On hand
                  </th>
                  <th scope="col" className={`${HEAD} text-right`}>
                    Reserved
                  </th>
                  <th scope="col" className={HEAD}>
                    Unit
                  </th>
                  <th scope="col" className={`${HEAD} text-right`}>
                    Stock value
                  </th>
                </tr>
              </thead>
              <tbody>
                {rows.map((item) => (
                  <ItemRow key={item.item_id} item={item} />
                ))}
              </tbody>
            </table>
          </div>
          {query.isError ? (
            <InlineError
              message={`Couldn’t load more items. ${queryError(query.error)}`}
              action={
                <Button size="compact" onClick={() => void query.fetchNextPage()}>
                  Try again
                </Button>
              }
            />
          ) : null}
          {query.hasNextPage && !query.isError ? (
            <div>
              <Button
                disabled={query.isFetchingNextPage}
                onClick={() => void query.fetchNextPage()}
              >
                {query.isFetchingNextPage ? "Loading" : "Show more"}
              </Button>
            </div>
          ) : null}
        </>
      )}
    </section>
  );
}
