//! The one list layout: header title and New, status tiles with totals that
//! filter, status tabs, search, rows (cards on a phone), more pages, and an
//! empty state with one action. Totals are the server's text per currency and
//! are never added together here.

import { useEffect, useState } from "react";
import { formatAmount } from "@finops/api-client";
import type { IconName } from "@finops/icons";
import { PageHeader } from "@finops/ui";
import {
  Badge,
  Button,
  EmptyState,
  IconChip,
  InlineError,
  Input,
  PaginationLoadMore,
  Skeleton,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
} from "@finops/ui/primitives";

import { Link } from "../../lib/router";
import { queryError } from "../../lib/ui-hooks";

export interface SummaryTile {
  /** The status it filters to. */
  value: string;
  label: string;
  count: number;
  totals: ReadonlyArray<{ currency: string; total: string }>;
}

const ALL = "ALL";

export function useDebounced<T>(value: T, delay = 250): T {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    const timer = setTimeout(() => setSettled(value), delay);
    return () => clearTimeout(timer);
  }, [value, delay]);
  return settled;
}

export interface ListState {
  isLoading: boolean;
  isError: boolean;
  error: unknown;
  refetch: () => unknown;
  hasNextPage: boolean;
  fetchNextPage: () => unknown;
  isFetchingNextPage: boolean;
}

export interface StandardListProps {
  title: string;
  /** What the rows are, in the plural and lower case. */
  noun: string;
  actions?: React.ReactNode;
  tiles?: SummaryTile[];
  tabs?: ReadonlyArray<{ value: string; label: string }>;
  /** The status shown; empty is every status. */
  status?: string;
  onStatus?: (status: string) => void;
  search?: string;
  onSearch?: (search: string) => void;
  list: ListState;
  count: number;
  emptyIcon: IconName;
  emptyMessage: string;
  emptyAction?: React.ReactNode;
  /** The `ListRow`s. */
  children?: React.ReactNode;
  /** The rows as a table, in place of `children`. */
  table?: React.ReactNode;
  /** Under the rows, for example the selection's own bar. */
  footer?: React.ReactNode;
  /** The rest of the list is loading by itself. */
  loadingAll?: boolean;
}

export function StandardList({
  title,
  noun,
  actions,
  tiles = [],
  tabs = [],
  status = "",
  onStatus,
  search,
  onSearch,
  list,
  count,
  emptyIcon,
  emptyMessage,
  emptyAction,
  children,
  table,
  footer,
  loadingAll = false,
}: StandardListProps): React.JSX.Element {
  const filtered = status !== "" || !!search?.trim();
  const body = (
    <>
      {list.isError && count === 0 ? (
        <InlineError
          message={`Couldn’t load ${noun}. ${queryError(list.error)}`}
          action={
            <Button size="compact" onClick={() => void list.refetch()}>
              Try again
            </Button>
          }
        />
      ) : list.isLoading ? (
        <div role="status" aria-label={`Loading ${noun}`} className="flex flex-col gap-2">
          <Skeleton className="h-16 w-full" />
          <Skeleton className="h-16 w-full" />
          <Skeleton className="h-16 w-full" />
        </div>
      ) : count === 0 ? (
        <EmptyState
          icon={filtered ? "search" : emptyIcon}
          message={filtered ? "No matches." : emptyMessage}
          action={filtered ? undefined : emptyAction}
        />
      ) : (
        (table ?? (
          <ul
            aria-label={title}
            className="m-0 flex list-none flex-col gap-2 p-0 sm:gap-0 sm:border-t sm:border-border"
          >
            {children}
          </ul>
        ))
      )}
      {list.isError && count > 0 ? (
        <InlineError
          message={`Couldn’t load more ${noun}. ${queryError(list.error)}`}
          action={
            <Button size="compact" onClick={() => void list.fetchNextPage()}>
              Try again
            </Button>
          }
        />
      ) : (
        <PaginationLoadMore
          hasMore={list.hasNextPage}
          pending={list.isFetchingNextPage || loadingAll}
          onLoadMore={() => void list.fetchNextPage()}
          label="Show more"
        />
      )}
      {footer}
    </>
  );
  return (
    <div className="mx-auto flex w-full max-w-app flex-col gap-4">
      <PageHeader title={title} actions={actions} />
      {tiles.length ? (
        <ul
          aria-label="Totals"
          className="m-0 grid list-none grid-cols-1 gap-2 p-0 sm:grid-cols-2 lg:grid-cols-4"
        >
          {tiles.map((tile) => {
            const on = status === tile.value;
            return (
              <li key={tile.value} className="flex min-w-0">
                <button
                  type="button"
                  data-slot="summary-tile"
                  aria-pressed={on}
                  onClick={() => onStatus?.(on ? "" : tile.value)}
                  // A phone gets one row per total, so a figure is never broken in two.
                  className={`flex w-full min-w-0 cursor-pointer flex-row flex-wrap items-center justify-between gap-1 rounded-card border bg-surface p-3 text-left text-text sm:flex-col sm:items-start sm:justify-start ${
                    on ? "border-accent" : "border-border hover:border-border-strong"
                  }`}
                >
                  <span className="text-sm text-text-2">{`${tile.label} · ${tile.count}`}</span>
                  {tile.totals.map((total) => (
                    <span
                      key={total.currency}
                      className="whitespace-nowrap text-lg font-semibold tabular-nums"
                    >
                      {formatAmount(total.total, total.currency)}
                    </span>
                  ))}
                </button>
              </li>
            );
          })}
        </ul>
      ) : null}
      {onSearch ? (
        <Input
          type="search"
          aria-label={`Search ${noun}`}
          placeholder={`Search ${noun}`}
          value={search ?? ""}
          onChange={(event) => onSearch(event.target.value)}
          className="sm:max-w-sm"
        />
      ) : null}
      {tabs.length > 1 ? (
        <Tabs
          value={status || ALL}
          onValueChange={(next) => onStatus?.(next === ALL ? "" : next)}
          className="flex flex-col gap-3"
        >
          <TabsList aria-label="Status">
            <TabsTrigger value={ALL}>All</TabsTrigger>
            {tabs.map((tab) => (
              <TabsTrigger key={tab.value} value={tab.value}>
                {tab.label}
              </TabsTrigger>
            ))}
          </TabsList>
          <TabsContent value={status || ALL} className="gap-3">
            {body}
          </TabsContent>
        </Tabs>
      ) : (
        <div className="flex flex-col gap-3">{body}</div>
      )}
    </div>
  );
}

export interface RowBadge {
  label: string;
  tone?: "neutral" | "success" | "danger";
}

export interface ListRowProps {
  /** Where the row goes; a row with no screen of its own is not a link. */
  href?: string;
  icon: IconName;
  initials?: string;
  title: string;
  meta?: string;
  /** Exact money text, already with its currency. */
  amount?: string;
  note?: string;
  badge?: RowBadge;
  /** The one thing to do from the list. */
  action?: React.ReactNode;
}

export function ListRow({
  href,
  icon,
  initials,
  title,
  meta,
  amount,
  note,
  badge,
  action,
}: ListRowProps): React.JSX.Element {
  const content = (
    <>
      <IconChip icon={icon} initials={initials} />
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="truncate text-base font-medium text-text">{title}</span>
        {meta ? <span className="truncate text-xs text-text-3">{meta}</span> : null}
      </span>
      <span className="flex shrink-0 flex-col items-end gap-1 text-right">
        {amount ? (
          <span className="text-sm font-medium whitespace-nowrap tabular-nums text-text">
            {amount}
          </span>
        ) : null}
        {note ? (
          <span className="text-xs whitespace-nowrap tabular-nums text-text-3">{note}</span>
        ) : null}
        {badge ? <Badge tone={badge.tone}>{badge.label}</Badge> : null}
      </span>
    </>
  );
  const shape = "flex min-h-11 min-w-0 flex-1 items-center gap-3 py-2";
  return (
    <li className="flex flex-col rounded-card border border-border bg-surface px-3 sm:flex-row sm:items-center sm:gap-3 sm:rounded-none sm:border-0 sm:border-b sm:bg-transparent sm:px-0">
      {href ? (
        <Link href={href} className={`${shape} text-text hover:bg-surface-2`}>
          {content}
        </Link>
      ) : (
        <div className={shape}>{content}</div>
      )}
      {action ? <div className="flex shrink-0 justify-end pb-2 sm:pb-0">{action}</div> : null}
    </li>
  );
}
