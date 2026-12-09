import * as React from "react";
import type { IconName } from "@finops/icons";

import { FilterBar } from "../components/form-field";
import { SearchField, Select } from "../components/input";
import { Button } from "../components/button";
import { RowSkeleton } from "../components/rows";
import { EmptyState, ErrorState } from "../components/rows";
import { CardShell } from "./cards";
import { Divider } from "../components/feedback";

export interface DataCardFilter {
  /** Period select value (e.g. "This month"). */
  period?: string;
  periods?: string[];
  onPeriodChange?: (value: string) => void;
  /** Search box plumbing. */
  search?: string;
  onSearchChange?: (value: string) => void;
  searchPlaceholder?: string;
  /** "Filters" ghost button. */
  onFilters?: () => void;
  /** Extra controls rendered inside the FilterBar. */
  extra?: React.ReactNode;
}

export interface DataCardProps extends Omit<React.HTMLAttributes<HTMLDivElement>, "title"> {
  title: string;
  icon?: IconName;
  subtitle?: string;
  filter?: DataCardFilter;
  loading?: boolean;
  error?: { message: string } | null;
  onRetry?: () => void;
  empty?: { title: string; body?: string; action?: React.ReactNode } | null;
  /** Row content — render Row components; dividers are inserted. */
  children: React.ReactNode;
  footer?: React.ReactNode;
}

/** DataCard — the shared "list card" organism: CardShell header + FilterBar
 * + row list with dividers + loading/error/empty states. Backs
 * TransactionTable, InvoiceTable, BillTable, ContactsTable, AccountTable,
 * AutomationTable, DocumentList on web. */
export function DataCard({
  title,
  subtitle,
  filter,
  loading = false,
  error,
  onRetry,
  empty,
  children,
  footer,
  className,
  style,
  ...props
}: DataCardProps) {
  const rows = React.Children.toArray(children).filter(Boolean);
  return (
    <CardShell
      title={title}
      subtitle={subtitle}
      aside={
        filter ? (
          <FilterBar>
            {filter.onSearchChange ? (
              <SearchField
                size="md"
                value={filter.search}
                onChange={(e) => filter.onSearchChange?.(e.currentTarget.value)}
                placeholder={filter.searchPlaceholder ?? "Search"}
                style={{ width: 240 }}
              />
            ) : null}
            {filter.onFilters ? (
              <Button variant="secondary" size="md" icon="filter" onClick={filter.onFilters}>
                Filters
              </Button>
            ) : null}
            {filter.onPeriodChange ? (
              <Select
                size="md"
                value={filter.period}
                onChange={(e) => filter.onPeriodChange?.(e.currentTarget.value)}
                aria-label="Period"
              >
                {(filter.periods ?? []).map((p) => (
                  <option key={p} value={p}>
                    {p}
                  </option>
                ))}
              </Select>
            ) : null}
            {filter.extra}
          </FilterBar>
        ) : undefined
      }
      className={className}
      style={style}
      {...props}
    >
      {error ? (
        <ErrorState title="Couldn’t load this list" body={error.message} onRetry={onRetry} />
      ) : loading ? (
        <div>
          {Array.from({ length: 5 }, (_, i) => (
            <RowSkeleton key={i} />
          ))}
        </div>
      ) : rows.length === 0 ? (
        <EmptyState
          icon={props.icon ?? "inbox"}
          title={empty?.title ?? "Nothing here yet"}
          body={empty?.body}
          action={empty?.action}
        />
      ) : (
        <div className="fu-reset">
          {rows.map((row, i) => (
            <React.Fragment key={i}>
              {i > 0 ? <Divider style={{ margin: "0 4px", width: "auto" }} /> : null}
              {row}
            </React.Fragment>
          ))}
        </div>
      )}
      {footer ? (
        <div
          className="fu-reset"
          style={{
            padding: "10px 16px",
            borderTop: "1px solid var(--lm-border)",
            display: "flex",
            justifyContent: "flex-end",
          }}
        >
          {footer}
        </div>
      ) : null}
    </CardShell>
  );
}
