import { Fragment, type ReactNode } from "react";

import { Button } from "@astryxdesign/core/Button";
import { List, ListItem } from "@astryxdesign/core/List";
import { Skeleton } from "@astryxdesign/core/Skeleton";
import { HStack, VStack } from "@astryxdesign/core/Stack";
import { Table, pixel } from "@astryxdesign/core/Table";
import type { TableColumn } from "@astryxdesign/core/Table";
import { Text } from "@astryxdesign/core/Text";

import { useCompactList } from "@/lib/breakpoint";

import { EmptyBlock, ErrorNotice } from "./Feedback";

/**
 * How a column appears when rows render as cards on narrow screens.
 * `title` is the row's name, `badge` its status, `meta` a labelled detail line,
 * `actions` buttons shown under the card, `hidden` is dropped.
 */
export type CardRole = "title" | "badge" | "meta" | "actions" | "hidden";

export interface Column<T> {
  key: string;
  header: string;
  render: (item: T) => ReactNode;
  align?: "start" | "center" | "end";
  /** Fixed column width in Astryx table units. Keeps button columns untruncated and in view. */
  minWidth?: number;
  /** Card layout role. Defaults to `meta`. */
  card?: CardRole;
  /** Card content when it must differ from the table cell, for example text instead of a link. */
  cardRender?: (item: T) => ReactNode;
}

interface DataTableProps<T> {
  /** Accessible name of the table or list. */
  label: string;
  columns: Column<T>[];
  rows: T[];
  getRowId: (item: T) => string;
  /** Where a tap on the whole card goes. */
  getRowHref?: (item: T) => string | undefined;
  /** Alternative to `getRowHref` for rows that open a dialog. */
  onRowActivate?: (item: T) => void;
  isPending: boolean;
  error: unknown;
  onRetry: () => void;
  empty: { title: string; description?: string; action?: ReactNode; icon?: ReactNode };
  hasMore?: boolean;
  isLoadingMore?: boolean;
  onLoadMore?: () => void;
  /** Force one presentation. Used by tests and by short embedded lists. */
  presentation?: "auto" | "table" | "cards";
}

type Row = Record<string, unknown>;

const SKELETON_ROWS = 5;

function toAstryxColumns<T>(columns: Column<T>[], skeleton: boolean): TableColumn<Row>[] {
  return columns.map((column) => ({
    key: column.key,
    header: column.header,
    align: column.align,
    ...(column.minWidth ? { width: pixel(column.minWidth) } : {}),
    renderCell: skeleton
      ? () => <Skeleton height="var(--spacing-4)" width="70%" />
      : (item: Row) => column.render(item as unknown as T),
  }));
}

function CardSkeleton({ label }: { label: string }) {
  return (
    <ul
      className="card-list"
      role="status"
      aria-busy="true"
      aria-label={`Loading ${label.toLowerCase()}`}
    >
      {Array.from({ length: SKELETON_ROWS }, (_, index) => (
        <li key={index} className="card-row">
          <VStack gap={2} className="card-skeleton">
            <Skeleton height="var(--spacing-5)" width="55%" index={index} />
            <Skeleton height="var(--spacing-4)" width="80%" index={index} />
            <Skeleton height="var(--spacing-4)" width="40%" index={index} />
          </VStack>
        </li>
      ))}
    </ul>
  );
}

function CardList<T>({
  label,
  columns,
  rows,
  getRowId,
  getRowHref,
  onRowActivate,
}: Pick<
  DataTableProps<T>,
  "label" | "columns" | "rows" | "getRowId" | "getRowHref" | "onRowActivate"
>) {
  const title = columns.find((column) => column.card === "title") ?? columns[0];
  const badge = columns.find((column) => column.card === "badge");
  const meta = columns.filter(
    (column) => column !== title && column !== badge && (column.card ?? "meta") === "meta",
  );
  const actions = columns.find((column) => column.card === "actions");

  return (
    <List className="card-list" aria-label={label}>
      {rows.map((item) => {
        const href = getRowHref?.(item);
        const id = getRowId(item);
        return (
          <Fragment key={id}>
            <ListItem
              label={title ? (title.cardRender ?? title.render)(item) : null}
              description={
                meta.length > 0 ? (
                  <VStack gap={0.5}>
                    {meta.map((column) => (
                      <HStack key={column.key} gap={1} vAlign="center" wrap="wrap">
                        <Text type="supporting">{column.header}</Text>
                        {(column.cardRender ?? column.render)(item)}
                      </HStack>
                    ))}
                  </VStack>
                ) : undefined
              }
              endContent={badge ? (badge.cardRender ?? badge.render)(item) : undefined}
              align="start"
              {...(href ? { href } : {})}
              {...(!href && onRowActivate ? { onClick: () => onRowActivate(item) } : {})}
            />
            {actions ? <li className="card-actions">{actions.render(item)}</li> : null}
          </Fragment>
        );
      })}
    </List>
  );
}

/**
 * Paged list with the four states every list needs: loading skeleton in the final
 * layout, empty (one sentence, one action), error with retry, and "Load more".
 * A table from 768px up; stacked, tappable cards below that.
 */
export function DataTable<T>({
  label,
  columns,
  rows,
  getRowId,
  getRowHref,
  onRowActivate,
  isPending,
  error,
  onRetry,
  empty,
  hasMore,
  isLoadingMore,
  onLoadMore,
  presentation = "auto",
}: DataTableProps<T>) {
  const compact = useCompactList();
  const cards = presentation === "cards" || (presentation === "auto" && compact);

  if (error && rows.length === 0) {
    return (
      <ErrorNotice
        error={error}
        title={`Could not load ${label.toLowerCase()}`}
        onRetry={onRetry}
      />
    );
  }
  if (isPending) {
    if (cards) return <CardSkeleton label={label} />;
    const placeholders = Array.from({ length: SKELETON_ROWS }, (_, index) => ({
      id: String(index),
    }));
    return (
      <div aria-busy="true" aria-label={`Loading ${label.toLowerCase()}`} role="status">
        <Table
          aria-hidden="true"
          data={placeholders}
          columns={toAstryxColumns(columns, true)}
          idKey="id"
        />
      </div>
    );
  }
  if (rows.length === 0) return <EmptyBlock {...empty} />;
  return (
    <VStack gap={3}>
      {cards ? (
        <CardList
          label={label}
          columns={columns}
          rows={rows}
          getRowId={getRowId}
          getRowHref={getRowHref}
          onRowActivate={onRowActivate}
        />
      ) : (
        <Table
          aria-label={label}
          data={rows as unknown as Row[]}
          columns={toAstryxColumns(columns, false)}
          idKey={(item) => getRowId(item as unknown as T)}
        />
      )}
      {error ? (
        <ErrorNotice error={error} title="Could not load more" onRetry={onLoadMore} />
      ) : null}
      {hasMore ? (
        <div>
          <Button
            label="Load more"
            variant="secondary"
            size={cards ? "lg" : "md"}
            isLoading={isLoadingMore}
            onClick={onLoadMore}
          />
        </div>
      ) : null}
    </VStack>
  );
}
