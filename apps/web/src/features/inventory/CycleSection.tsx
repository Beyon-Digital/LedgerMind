//! Order and purchase cycles on the Turnaround page: how many days a sales
//! order line took from the order to the delivery that completed it, or a
//! purchase order line from approval to the receipt that completed it, overall
//! and per stock item. The purchase cycle also shows the lead time the item's
//! reorder rules declare. A range in which nothing was completed says so.

import { Button, EmptyState, InlineError, Skeleton } from "@finops/ui/primitives";

import { queryError } from "../../lib/ui-hooks";
import type { CycleGroup, CycleReport } from "./turnaroundApi";
import { cycleSentence, daysText, leadTimeText } from "./turnaroundModel";

function Cell({
  label,
  children,
  className,
}: {
  label: string;
  children: React.ReactNode;
  className?: string;
}): React.JSX.Element {
  return (
    <div
      className={`flex items-baseline justify-between gap-3 @3xl:block @3xl:text-right ${className ?? ""}`}
    >
      <span className="text-xs text-text-3 @3xl:sr-only">{label}</span>
      <span className="text-sm tabular-nums text-text">{children}</span>
    </div>
  );
}

function GroupRow({
  group,
  withLead,
}: {
  group: CycleGroup;
  withLead: boolean;
}): React.JSX.Element {
  return (
    <li className="grid grid-cols-1 gap-2 border-b border-border py-3 @3xl:grid-cols-12 @3xl:items-center">
      <div className="flex min-w-0 flex-col gap-1 @3xl:col-span-4">
        <span className="text-sm font-medium text-text">
          {group.item_name ?? "Items not tracked in stock"}
        </span>
        {group.sku ? <span className="text-xs text-text-3">{group.sku}</span> : null}
      </div>
      <Cell label="Lines" className="@3xl:col-span-1">
        {group.count}
      </Cell>
      <Cell label="Average" className="@3xl:col-span-2">
        {daysText(group.average_days)}
      </Cell>
      <Cell label="Median" className="@3xl:col-span-2">
        {daysText(group.median_days)}
      </Cell>
      <Cell label="Slowest" className="@3xl:col-span-1">
        {daysText(String(group.slowest_days))}
      </Cell>
      {withLead ? (
        <Cell label="Declared lead time" className="@3xl:col-span-2">
          {leadTimeText(group.declared_lead_time_min_days, group.declared_lead_time_max_days)}
        </Cell>
      ) : null}
    </li>
  );
}

export function CycleSection({
  label,
  data,
  loading,
  error,
  onRetry,
  withLead,
  emptyMessage,
}: {
  /** What the section is called, for its list and its loading state. */
  label: string;
  data: CycleReport | undefined;
  loading: boolean;
  error: unknown;
  onRetry: () => void;
  withLead: boolean;
  emptyMessage: string;
}): React.JSX.Element {
  if (loading) {
    return (
      <div role="status" aria-label={`Loading ${label}`} className="flex flex-col gap-2">
        <Skeleton className="h-6 w-full" />
        <Skeleton className="h-11 w-full" />
      </div>
    );
  }
  if (error) {
    return (
      <InlineError
        message={`${label} could not be loaded. ${queryError(error)}`}
        action={
          <Button size="compact" onClick={onRetry}>
            Try again
          </Button>
        }
      />
    );
  }
  if (!data?.overall) return <EmptyState icon="clock" message={emptyMessage} />;
  return (
    <div className="@container flex flex-col gap-3">
      <p className="m-0 text-sm text-text">{cycleSentence(data.overall)}.</p>
      {data.groups.length > 1 || (data.groups.length === 1 && withLead) ? (
        <>
          <div
            aria-hidden="true"
            className="hidden grid-cols-12 gap-3 border-b border-border pb-2 text-xs text-text-3 @3xl:grid"
          >
            <span className="col-span-4">Item</span>
            <span className="col-span-1 text-right">Lines</span>
            <span className="col-span-2 text-right">Average</span>
            <span className="col-span-2 text-right">Median</span>
            <span className="col-span-1 text-right">Slowest</span>
            {withLead ? <span className="col-span-2 text-right">Declared lead time</span> : null}
          </div>
          <ul aria-label={label} className="m-0 flex list-none flex-col p-0">
            {data.groups.map((group) => (
              <GroupRow key={group.item_id ?? "no-item"} group={group} withLead={withLead} />
            ))}
          </ul>
        </>
      ) : null}
    </div>
  );
}
