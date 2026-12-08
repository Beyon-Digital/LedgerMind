//! Cash in and out for six months, one chart per currency (currencies are never
//! added together). Bar lengths are the only use of numbers: every amount shown
//! is the server's own text, in the readout (hover, tap or keyboard) and in the
//! table.

import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { ChartColumn, Table2 } from "lucide-react";
import { formatAmount, isMoneyString, scaledMoney } from "@finops/api-client";
import { Button, EmptyState, InlineError, SectionTitle, Skeleton } from "@finops/ui/primitives";

import { stale } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { cashFlowMonthly, listKeys, type CashMonth } from "../lists/api";
import "./cash-chart.css";

export const CASH_MONTHS = 6;

export function monthWords(month: string, withYear = false): string {
  const date = new Date(`${month}-01T00:00:00Z`);
  if (Number.isNaN(date.getTime())) return month;
  return date.toLocaleDateString("en", {
    month: "short",
    year: withYear ? "numeric" : undefined,
    timeZone: "UTC",
  });
}

const moved = (row: CashMonth) =>
  [row.cash_in, row.cash_out].some((v) => isMoneyString(v) && scaledMoney(v) !== 0n);

/** For drawing only. */
const length = (value: string) => Math.max(0, Number(value) || 0);

function Chart({ currency, rows }: { currency: string; rows: CashMonth[] }): React.JSX.Element {
  const [chosen, setChosen] = useState<number | null>(null);
  const at = chosen ?? rows.length - 1;
  const row = rows[at]!;
  const peak = Math.max(...rows.flatMap((r) => [length(r.cash_in), length(r.cash_out)]), 0);
  const height = (value: string) => `${peak > 0 ? (length(value) / peak) * 100 : 0}%`;
  const money = (value: string) => formatAmount(value, currency);
  const step = (event: React.KeyboardEvent<HTMLButtonElement>, index: number) => {
    const next =
      event.key === "ArrowLeft" ? index - 1 : event.key === "ArrowRight" ? index + 1 : -1;
    if (next < 0 || next >= rows.length) return;
    event.preventDefault();
    setChosen(next);
    const sibling = event.currentTarget.parentElement?.children[next];
    if (sibling instanceof HTMLElement) sibling.focus();
  };
  return (
    <div className="flex flex-col gap-2">
      <dl
        aria-live="polite"
        data-testid={`cash-readout-${currency}`}
        className="m-0 grid grid-cols-1 gap-1 sm:grid-cols-4 sm:gap-3"
      >
        <div className="flex justify-between gap-2 sm:flex-col sm:gap-0">
          <dt className="text-xs text-text-3">Month</dt>
          <dd className="m-0 text-sm font-medium text-text">{monthWords(row.month, true)}</dd>
        </div>
        {(
          [
            ["Money in", row.cash_in],
            ["Money out", row.cash_out],
            ["Net", row.net],
          ] as const
        ).map(([label, value]) => (
          <div key={label} className="flex justify-between gap-2 sm:flex-col sm:gap-0">
            <dt className="text-xs text-text-3">{label}</dt>
            <dd className="m-0 whitespace-nowrap text-sm font-medium tabular-nums text-text">
              {money(value)}
            </dd>
          </div>
        ))}
      </dl>
      <div role="group" aria-label={`Months, ${currency}`} className="flex gap-1">
        {rows.map((entry, index) => (
          <button
            key={entry.month}
            type="button"
            data-slot="cash-month"
            aria-pressed={index === at}
            aria-label={`${monthWords(entry.month, true)}: money in ${money(entry.cash_in)}, money out ${money(entry.cash_out)}`}
            onPointerEnter={() => setChosen(index)}
            onFocus={() => setChosen(index)}
            onClick={() => setChosen(index)}
            onKeyDown={(event) => step(event, index)}
            className="lm-cash-month flex min-w-0 flex-1 cursor-pointer flex-col items-center gap-1 rounded-md text-text-2"
          >
            <span className="lm-cash-bars">
              <span className="lm-cash-bar lm-cash-in" style={{ height: height(entry.cash_in) }} />
              <span
                className="lm-cash-bar lm-cash-out"
                style={{ height: height(entry.cash_out) }}
              />
            </span>
            <span className="text-xs">{monthWords(entry.month)}</span>
          </button>
        ))}
      </div>
    </div>
  );
}

function CashTable({ currency, rows }: { currency: string; rows: CashMonth[] }): React.JSX.Element {
  return (
    <div className="overflow-x-auto">
      <table className="w-full text-sm text-text">
        <caption className="sr-only">{`Cash in and out, ${currency}`}</caption>
        <thead>
          <tr className="text-xs text-text-3">
            <th scope="col" className="py-2 text-left font-medium">
              Month
            </th>
            <th scope="col" className="py-2 text-right font-medium">
              Money in
            </th>
            <th scope="col" className="py-2 text-right font-medium">
              Money out
            </th>
            <th scope="col" className="py-2 text-right font-medium">
              Net
            </th>
          </tr>
        </thead>
        <tbody>
          {rows.map((row) => (
            <tr key={row.month}>
              <th scope="row" className="py-2 text-left font-normal">
                {monthWords(row.month, true)}
              </th>
              <td className="py-2 text-right whitespace-nowrap tabular-nums">
                {formatAmount(row.cash_in, currency)}
              </td>
              <td className="py-2 text-right whitespace-nowrap tabular-nums">
                {formatAmount(row.cash_out, currency)}
              </td>
              <td className="py-2 text-right whitespace-nowrap tabular-nums">
                {formatAmount(row.net, currency)}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

export function CashFlowChart(): React.JSX.Element {
  const tenant = useActiveTenant();
  const [table, setTable] = useState(false);
  const query = useQuery({
    queryKey: listKeys.cashFlow(tenant),
    staleTime: stale.reports,
    queryFn: ({ signal }) => cashFlowMonthly(CASH_MONTHS, { signal }),
  });
  const currencies = [...new Set((query.data ?? []).map((row) => row.currency))];
  const any = (query.data ?? []).some(moved);
  return (
    <section
      aria-labelledby="cash-flow-title"
      className="lm-cash flex min-w-0 flex-col gap-3 rounded-lg border border-border bg-surface p-4"
    >
      <SectionTitle
        icon="trend"
        id="cash-flow-title"
        aside={
          any ? (
            <Button
              variant="ghost"
              size="icon"
              aria-label="Show as table"
              title={table ? "Show as chart" : "Show as table"}
              aria-pressed={table}
              onClick={() => setTable((on) => !on)}
            >
              {table ? <ChartColumn aria-hidden="true" /> : <Table2 aria-hidden="true" />}
            </Button>
          ) : null
        }
      >
        Cash in and out
      </SectionTitle>
      {query.isError ? (
        <InlineError
          message={`Couldn’t load cash in and out. ${queryError(query.error)}`}
          action={
            <Button size="compact" onClick={() => void query.refetch()}>
              Try again
            </Button>
          }
        />
      ) : query.isLoading ? (
        <div role="status" aria-label="Loading cash in and out">
          <Skeleton className="h-16 w-full" />
        </div>
      ) : !any ? (
        <EmptyState
          className="py-2"
          icon={null}
          message={`No money moved in the last ${CASH_MONTHS} months.`}
        />
      ) : (
        <>
          {table ? null : (
            <ul aria-label="Legend" className="m-0 flex list-none gap-4 p-0 text-sm text-text-2">
              <li className="flex items-center gap-2">
                <span aria-hidden="true" className="lm-cash-swatch lm-cash-in" />
                Money in
              </li>
              <li className="flex items-center gap-2">
                <span aria-hidden="true" className="lm-cash-swatch lm-cash-out" />
                Money out
              </li>
            </ul>
          )}
          {currencies.map((currency) => {
            const rows = (query.data ?? []).filter((row) => row.currency === currency);
            return table ? (
              <CashTable key={currency} currency={currency} rows={rows} />
            ) : (
              <Chart key={currency} currency={currency} rows={rows} />
            );
          })}
        </>
      )}
    </section>
  );
}
