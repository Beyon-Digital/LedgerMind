//! Home's cash chart: six months of money in and out, as the server says it.

import React from "react";
import { useQuery } from "@tanstack/react-query";
import { formatAmount, scaledMoney } from "@finops/api-client";
import { CashFlowCard, NText, useTheme } from "@finops/ui-native";

import { afterBook } from "../../lib/after-book";
import { usePrimaryBook } from "../../lib/finance";
import { stale, workspaceKeys } from "../../lib/query";
import { cashFlowMonthly } from "../../lib/standard";
import { useActiveTenant } from "../../lib/ui-hooks";
import { DashboardCard } from "./DashboardCard";

const CASH_MONTHS = 6;

/** "Dec 2026" for the wire's `YYYY-MM`. */
export function monthWords(month: string): string {
  const date = new Date(`${month}-01T00:00:00Z`);
  if (Number.isNaN(date.getTime())) return month;
  return date.toLocaleDateString(undefined, {
    month: "short",
    year: "numeric",
    timeZone: "UTC",
  });
}

function Quiet({ children }: { children: string }): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <NText variant="small" color={colors.textSecondary}>
      {children}
    </NText>
  );
}

export function CashFlow({
  hideEmpty = false,
}: {
  /** Shown only once it has something to show: a new business. */
  hideEmpty?: boolean;
}): React.JSX.Element | null {
  const tenant = useActiveTenant();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const read = useQuery({
    queryKey: [...workspaceKeys.reports(tenant), "cash-monthly", bookId],
    staleTime: stale.overview,
    enabled: book.data !== undefined,
    queryFn: ({ signal }) => cashFlowMonthly(CASH_MONTHS, bookId, { signal }),
  });
  const flow = afterBook(book, read);
  const rows = flow.data ?? [];
  // The server sends every month, zeros included: all zeros is "no movement".
  const moved = rows.some(
    (row) =>
      scaledMoney(row.cash_in) !== 0n || scaledMoney(row.cash_out) !== 0n,
  );
  const currencies = moved ? [...new Set(rows.map((row) => row.currency))] : [];

  if (hideEmpty && !flow.isError && currencies.length === 0) return null;
  if (flow.isLoading || flow.isError || currencies.length === 0) {
    return (
      <DashboardCard
        icon="chart"
        title="Cash in and out"
        loading={flow.isLoading}
        failed={flow.isError}
        onRetry={() => void flow.refetch()}
      >
        <Quiet>No cash movement in the last 6 months</Quiet>
      </DashboardCard>
    );
  }
  return (
    <>
      {currencies.map((currency) => (
        <CashFlowCard
          key={currency}
          subtitle={`Last ${CASH_MONTHS} months · ${currency}`}
          rows={rows
            .filter((row) => row.currency === currency)
            .map((row) => ({
              key: row.month,
              month: monthWords(row.month),
              inflow: row.cash_in,
              outflow: row.cash_out,
              inflowText: formatAmount(row.cash_in, currency),
              outflowText: formatAmount(row.cash_out, currency),
            }))}
        />
      ))}
    </>
  );
}
