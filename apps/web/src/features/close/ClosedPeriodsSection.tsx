//! Closed periods, newest first, each with the way back: a CLOSED period can
//! be reopened (through an approval); a LOCKED one is final and says so.

import type { FiscalPeriodRead } from "@finops/api-client";

import { Badge } from "@finops/ui/primitives";

import { plainDate } from "./close-messages";
import { ReopenPeriodDialog } from "./ReopenPeriodDialog";

const SHOWN_PERIODS = 6;

export function closedPeriodsOf(periods: readonly FiscalPeriodRead[]): FiscalPeriodRead[] {
  return periods
    .filter((p) => p.state === "CLOSED" || p.state === "LOCKED")
    .sort((a, b) => b.start_date.localeCompare(a.start_date));
}

export function ClosedPeriodsSection({
  bookId,
  periods,
  onReopened,
}: {
  bookId: string;
  periods: readonly FiscalPeriodRead[];
  onReopened?: (periodId: string) => void;
}): React.JSX.Element | null {
  const closed = closedPeriodsOf(periods).slice(0, SHOWN_PERIODS);
  if (closed.length === 0) return null;
  return (
    <section aria-labelledby="closed-periods-heading" className="mt-8 flex flex-col gap-3">
      <h2 id="closed-periods-heading" className="text-xl font-semibold text-text">
        Closed periods
      </h2>
      <ul className="flex flex-col">
        {closed.map((period) => (
          <li
            key={period.id}
            className="flex min-h-11 flex-wrap items-center justify-between gap-3 border-b border-border py-2 last:border-b-0"
          >
            <span className="flex min-w-0 flex-col">
              <span className="text-sm font-medium text-text">{period.name}</span>
              <span className="text-xs text-text-3">
                {plainDate(period.start_date)} to {plainDate(period.end_date)}
              </span>
            </span>
            <span className="flex items-center gap-3">
              <Badge>{period.state === "LOCKED" ? "Locked" : "Closed"}</Badge>
              {period.state === "CLOSED" ? (
                <ReopenPeriodDialog
                  bookId={bookId}
                  period={period}
                  size="compact"
                  onReopened={onReopened}
                />
              ) : null}
            </span>
          </li>
        ))}
      </ul>
    </section>
  );
}
