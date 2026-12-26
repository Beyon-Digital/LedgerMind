//! Shared expert-workbench scaffolding (UX v2.0.1): the page shell with
//! book-scope + period-scope selectors, dense tables, and the small
//! structural blocks (kv grid, section headers, lookup cards) every
//! accountant-facing tool reuses. Pages keep their own feature dirs; only
//! genuinely cross-tool structure lives here.

import * as React from "react";
import { useQuery } from "@tanstack/react-query";

import type { IconName } from "@finops/icons";
import { DataCard, PageHeader, Select, Segmented, Text } from "@finops/ui";
import { listBookOptions, type BookOption } from "../../lib/workbench";
import { usePrimaryBook, displayMoney } from "../../lib/finance";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import type { WirePage } from "../../lib/workbench";

export { displayMoney };
export * from "./helpers";

// ---------------------------------------------------------------------------
// Scope selectors
// ---------------------------------------------------------------------------

/** Book-scope selector state — defaults to the active primary book; the
 * Select lists every book so the surface can answer "which book am I in". */
export function useBookScope(): {
  bookId: string | null;
  setBookId: (id: string) => void;
  books: BookOption[];
  loading: boolean;
  error: string | null;
} {
  const tenant = useActiveTenant();
  const primary = usePrimaryBook();
  const booksQuery = useQuery({
    queryKey: [...workspaceKeys.books(tenant), "options"],
    staleTime: stale.tenants,
    queryFn: ({ signal }) => listBookOptions({ signal }),
  });
  const [chosen, setChosen] = React.useState<string | null>(null);
  const bookId = chosen ?? primary.data ?? null;
  return {
    bookId,
    setBookId: setChosen,
    books: booksQuery.data ?? [],
    loading: primary.isLoading || booksQuery.isLoading,
    error: primary.error || booksQuery.error ? queryError(primary.error ?? booksQuery.error) : null,
  };
}

/** The <Select> element for {@link useBookScope} — pass into DataCard
 * `filter.extra` or Workbench's `scope` slot. */
export function BookScopeSelect({
  scope,
  style,
}: {
  scope: ReturnType<typeof useBookScope>;
  style?: React.CSSProperties;
}): React.JSX.Element | null {
  if (scope.books.length <= 1) return null;
  return (
    <Select
      size="md"
      value={scope.bookId ?? ""}
      onChange={(e) => scope.setBookId(e.currentTarget.value)}
      aria-label="Book"
      style={style}
    >
      {scope.books.map((b) => (
        <option key={b.id} value={b.id}>
          {b.name}
        </option>
      ))}
    </Select>
  );
}

/** Named period scopes matching the DataCard period filter idiom. */
export const PERIOD_OPTIONS = ["This month", "This quarter", "This year", "All"] as const;
export type PeriodScope = (typeof PERIOD_OPTIONS)[number];

/** Period → [from,to] YYYY-MM-DD bounds; "All" returns nulls (unscoped). */
export function periodBounds(period: PeriodScope): { from: string | null; to: string | null } {
  const now = new Date();
  const y = now.getUTCFullYear();
  const m = now.getUTCMonth();
  const q = Math.floor(m / 3) * 3;
  const iso = (d: Date) => d.toISOString().slice(0, 10);
  const end = iso(now);
  switch (period) {
    case "This month":
      return { from: `${y}-${String(m + 1).padStart(2, "0")}-01`, to: end };
    case "This quarter":
      return { from: `${y}-${String(q + 1).padStart(2, "0")}-01`, to: end };
    case "This year":
      return { from: `${y}-01-01`, to: end };
    case "All":
      return { from: null, to: null };
  }
}

export function usePeriodScope(): {
  period: PeriodScope;
  setPeriod: (p: PeriodScope) => void;
  bounds: { from: string | null; to: string | null };
} {
  const [period, setPeriod] = React.useState<PeriodScope>("All");
  return { period, setPeriod, bounds: periodBounds(period) };
}

// ---------------------------------------------------------------------------
// Page shell
// ---------------------------------------------------------------------------

export interface WorkbenchProps {
  /** Design-map screen title. */
  title: string;
  subtitle?: string;
  /** Right side of the PageHeader (primary/secondary actions). */
  actions?: React.ReactNode;
  /** Scope selector row (e.g. <BookScopeSelect/> + Segmented) — sits between
   * the header and the content, matching the design's scoped sidebar on
   * desktop and a filter strip on phone. */
  scope?: React.ReactNode;
  children: React.ReactNode;
  /** Max content width (dense tables stay readable ultra-wide). */
  width?: number;
}

export function Workbench({
  title,
  subtitle,
  actions,
  scope,
  children,
  width,
}: WorkbenchProps): React.JSX.Element {
  return (
    <div className="lm-page" style={width ? { maxWidth: width } : undefined}>
      <PageHeader title={title} subtitle={subtitle} actions={actions} />
      {scope ? <div className="lm-wb-scope">{scope}</div> : null}
      <div className="lm-wb-body">{children}</div>
    </div>
  );
}

// ---------------------------------------------------------------------------
// Dense table — a real table laid out as CSS-grid "spreadsheet" rows
// ---------------------------------------------------------------------------

export interface DenseColumn<T> {
  /** Header label (rendered small/tertiary). */
  label: string;
  /** Grid track — e.g. "2fr", "120px". Defaults to 1fr. */
  width?: string;
  align?: "left" | "right";
  render: (row: T, index: number) => React.ReactNode;
}

interface DenseTableProps<T> {
  /** What the table lists: its accessible name. */
  label: string;
  columns: DenseColumn<T>[];
  rows: T[];
  getKey: (row: T, index: number) => React.Key;
  /** Opens the row: a button in its first cell, and a click anywhere on it. */
  onRowClick?: (row: T) => void;
}

/** What a click on the row itself must leave alone. */
const OWN_CLICK = "a,button,input,select,textarea,label";

/** DenseTable — the workbench "table" idiom: a compact header row plus one
 * line per record. For read-first expert surfaces — no virtualization, pages
 * stay modest.
 *
 * The rows are laid out with CSS grid, and a browser drops an element's table
 * meaning when its display changes, so each part also states its role. */
export function DenseTable<T>({
  label,
  columns,
  rows,
  getKey,
  onRowClick,
}: DenseTableProps<T>): React.JSX.Element {
  const line: React.CSSProperties = {
    gridTemplateColumns: columns.map((c) => c.width ?? "1fr").join(" "),
    minWidth: columns.length > 3 ? 560 : undefined,
  };
  const text = (c: DenseColumn<T>, children: React.ReactNode, header = false) => (
    <Text
      className={header ? undefined : "lm-wb-cell-value"}
      variant={header ? "small" : "smallMedium"}
      color={header ? "tertiary" : "primary"}
      truncate={header || c.align !== "right"}
      tabular={c.align === "right"}
      style={{ textAlign: c.align ?? "left", minWidth: 0 }}
    >
      {children}
    </Text>
  );
  return (
    <div className="lm-wb-table" style={{ overflowX: "auto" }}>
      <table role="table" aria-label={label}>
        <thead role="rowgroup">
          <tr role="row" className="lm-wb-tr lm-wb-tr-head" style={line}>
            {columns.map((c) => (
              <th key={c.label} role="columnheader" scope="col">
                {text(c, c.label, true)}
              </th>
            ))}
          </tr>
        </thead>
        <tbody role="rowgroup">
          {rows.map((row, i) => (
            <tr
              key={getKey(row, i)}
              role="row"
              className={`lm-wb-tr${onRowClick ? " lm-wb-tr--opens" : ""}`}
              style={line}
              onClick={
                onRowClick
                  ? (e) => {
                      if (e.target instanceof Element && e.target.closest(OWN_CLICK)) return;
                      onRowClick(row);
                    }
                  : undefined
              }
            >
              {columns.map((c, at) => (
                <td
                  key={c.label}
                  role="cell"
                  className={`lm-wb-cell${c.align === "right" ? " lm-wb-cell--numeric" : ""}`}
                >
                  {/* A phone hides the headings and names each value instead;
                      the heading already says it to a screen reader. */}
                  <span className="lm-wb-cell-label" aria-hidden="true">
                    {c.label}
                  </span>
                  {text(
                    c,
                    onRowClick && at === 0 ? (
                      <button type="button" className="lm-wb-open" onClick={() => onRowClick(row)}>
                        <span className="lm-sr-only">Open </span>
                        {c.render(row, i)}
                      </button>
                    ) : (
                      c.render(row, i)
                    ),
                  )}
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

// ---------------------------------------------------------------------------
// TableCard — DenseTable wrapped in the shared list-card shell (handles
// loading / error / empty + the FilterBar plumbing)
// ---------------------------------------------------------------------------

interface TableCardProps<T> {
  title: string;
  subtitle?: string;
  columns: DenseColumn<T>[];
  rows: T[];
  getKey: (row: T, index: number) => React.Key;
  onRowClick?: (row: T) => void;
  loading?: boolean;
  error?: string | null;
  onRetry?: () => void;
  emptyTitle: string;
  emptyBody?: string;
  emptyAction?: React.ReactNode;
  /** What the card holds: drawn by the title and on its empty state. */
  icon?: IconName;
  filter?: React.ComponentProps<typeof DataCard>["filter"];
  footer?: React.ReactNode;
}

export function TableCard<T>({
  title,
  subtitle,
  columns,
  rows,
  getKey,
  onRowClick,
  loading,
  error,
  onRetry,
  emptyTitle,
  emptyBody,
  emptyAction,
  icon,
  filter,
  footer,
}: TableCardProps<T>): React.JSX.Element {
  // A search box over a list with nothing in it has nothing to search. Other
  // controls stay: they may be what emptied the list.
  const onlySearch =
    filter != null &&
    filter.onSearchChange != null &&
    !filter.extra &&
    !filter.onFilters &&
    !filter.onPeriodChange;
  const idleSearch =
    onlySearch && !filter.search?.trim() && !loading && !error && rows.length === 0;
  return (
    <DataCard
      title={title}
      icon={icon}
      subtitle={subtitle}
      filter={idleSearch ? undefined : filter}
      loading={loading}
      error={error ? { message: error } : null}
      onRetry={onRetry}
      empty={{
        title: emptyTitle,
        body: emptyBody,
        action: emptyAction,
      }}
      footer={footer}
    >
      {rows.length ? (
        <DenseTable
          label={title}
          columns={columns}
          rows={rows}
          getKey={getKey}
          onRowClick={onRowClick}
        />
      ) : (
        []
      )}
    </DataCard>
  );
}

// ---------------------------------------------------------------------------
// Key-value grid — the "facts" block for detail headers/manifests
// ---------------------------------------------------------------------------

export interface FactItem {
  label: string;
  value: React.ReactNode;
}

export function FactGrid({ facts }: { facts: FactItem[] }): React.JSX.Element {
  return (
    <div className="lm-wb-facts">
      {facts.map((f) => (
        <div className="lm-wb-fact" key={f.label}>
          <Text variant="small" color="tertiary" truncate>
            {f.label}
          </Text>
          <div style={{ marginTop: 2, minWidth: 0 }}>
            {typeof f.value === "string" || typeof f.value === "number" ? (
              <Text variant="smallMedium" color="primary" truncate>
                {f.value}
              </Text>
            ) : (
              f.value
            )}
          </div>
        </div>
      ))}
    </div>
  );
}

// ---------------------------------------------------------------------------
// Lookup card — the honest-id-search pattern for thin-coverage domains:
// "get-by-id" reads have no list op, so the workbench offers a direct
// lookup (paste an id/key) plus an honest gap notice.
// ---------------------------------------------------------------------------

export function useLookup(onLookup: (id: string) => void): {
  value: string;
  setValue: (v: string) => void;
  submit: (e?: React.FormEvent) => void;
} {
  const [value, setValue] = React.useState("");
  const submit = (e?: React.FormEvent) => {
    e?.preventDefault();
    const v = value.trim();
    if (v) onLookup(v);
  };
  return { value, setValue, submit };
}

/** Segmented helper kept tiny for the common "tab" pattern across cards. */
export function ScopeTabs<T extends string>({
  value,
  onChange,
  options,
}: {
  value: T;
  onChange: (v: T) => void;
  options: { value: T; label: string }[];
}): React.JSX.Element {
  return <Segmented options={options} value={value} onChange={onChange} />;
}

// ---------------------------------------------------------------------------
// Query helpers — list-page query boilerplate matching lib/query.ts
// ---------------------------------------------------------------------------

/** Flatten a `WirePage` result set for paged list surfaces. */
export function useWirePage<T>(
  items: T[] | undefined,
  loading: boolean,
): { rows: T[]; more: boolean } {
  void loading;
  return { rows: items ?? [], more: false };
}

/** Small fetch wrapper: workbenches read one page and offer "load more"
 * when a cursor exists (WirePage already exposes next_cursor). */
export function firstPage<T>(page: WirePage<T> | undefined): T[] {
  return page?.items ?? [];
}
