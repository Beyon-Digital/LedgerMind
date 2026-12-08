//! The money cards of Home (requirement 2.1): bank accounts, invoices owed to
//! you, bills to pay, profit and loss, and six months of cash in and out. Every
//! amount is the server's exact text (requirement 2.4).

import React from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";
import { useQuery } from "@tanstack/react-query";
import { formatAmount, scaledMoney } from "@finops/api-client";
import {
  CashFlowCard,
  Kv,
  ListRow,
  MoneyText,
  NIcon,
  NText,
  useTheme,
} from "@finops/ui-native";

import { afterBook } from "../../lib/after-book";
import { usePrimaryBook } from "../../lib/finance";
import { stale, workspaceKeys } from "../../lib/query";
import { cashFlowMonthly, incomeStatementMonthly } from "../../lib/standard";
import { useBankSummaries } from "../../lib/standard-hooks";
import { useActiveTenant } from "../../lib/ui-hooks";
import { getMoneySnapshot, type MoneyFigure } from "../money/api";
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

export function BankCard(): React.JSX.Element {
  const router = useRouter();
  const accounts = useBankSummaries();
  const rows = accounts.data ?? [];
  return (
    <DashboardCard
      icon="bank"
      title="Bank accounts"
      loading={accounts.isLoading}
      failed={accounts.isError}
      onRetry={() => void accounts.refetch()}
      openLabel="View banking"
      onOpen={() => router.push("/banking" as never)}
    >
      {rows.length === 0 ? <Quiet>No bank accounts yet</Quiet> : null}
      {rows.map((account) => (
        <ListRow
          key={account.bank_account_id}
          style={{ paddingHorizontal: 0 }}
          title={account.display_name}
          subtitle={
            account.to_review_count > 0
              ? `${account.to_review_count} to review`
              : "Nothing to review"
          }
          amount={formatAmount(account.book_balance, account.currency)}
          onPress={() =>
            router.push(
              (account.to_review_count > 0
                ? `/banking/review?bank_account_id=${account.bank_account_id}`
                : "/banking") as never,
            )
          }
        />
      ))}
    </DashboardCard>
  );
}

function useSnapshot() {
  const tenant = useActiveTenant();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const snapshot = useQuery({
    queryKey: [...workspaceKeys.books(tenant), "money-snapshot", bookId],
    staleTime: stale.overview,
    enabled: bookId != null,
    queryFn: ({ signal }) => getMoneySnapshot(bookId, null, { signal }),
  });
  return {
    figures: snapshot.data?.figures ?? [],
    loading: book.isLoading || snapshot.isLoading,
    failed: book.isError || snapshot.isError,
    retry: () => void (book.isError ? book.refetch?.() : snapshot.refetch()),
  };
}

const owing = (figures: MoneyFigure[], key: string): MoneyFigure[] =>
  figures.filter((f) => f.key === key && scaledMoney(f.amount) !== 0n);

function Owed({
  figures,
  outstanding,
  overdue,
  none,
}: {
  figures: MoneyFigure[];
  outstanding: string;
  overdue: string;
  none: string;
}): React.JSX.Element {
  const { colors } = useTheme();
  const total = owing(figures, outstanding);
  const late = owing(figures, overdue);
  if (total.length === 0) return <Quiet>{none}</Quiet>;
  return (
    <View style={{ gap: 4 }}>
      {total.map((f) => (
        <MoneyText
          key={f.currency}
          variant="title"
          amount={formatAmount(f.amount, f.currency)}
        />
      ))}
      {late.map((f) => (
        <View
          key={f.currency}
          style={{ flexDirection: "row", gap: 6, alignItems: "center" }}
        >
          <NIcon name="warning" size={14} color={colors.dangerDefault} />
          <NText variant="small" color={colors.dangerDefault}>
            {`Overdue ${formatAmount(f.amount, f.currency)}`}
          </NText>
        </View>
      ))}
    </View>
  );
}

export function OwedCards(): React.JSX.Element {
  const router = useRouter();
  const state = useSnapshot();
  return (
    <>
      <DashboardCard
        icon="money-in"
        title="Invoices owed to you"
        loading={state.loading}
        failed={state.failed}
        onRetry={state.retry}
        openLabel="View invoices"
        onOpen={() => router.push("/money/incoming" as never)}
      >
        <Owed
          figures={state.figures}
          outstanding="ar_outstanding"
          overdue="ar_overdue"
          none="Nothing owed to you"
        />
      </DashboardCard>
      <DashboardCard
        icon="money-out"
        title="Bills to pay"
        loading={state.loading}
        failed={state.failed}
        onRetry={state.retry}
        openLabel="View bills"
        onOpen={() => router.push("/money/bills" as never)}
      >
        <Owed
          figures={state.figures}
          outstanding="ap_outstanding"
          overdue="ap_overdue"
          none="Nothing to pay"
        />
      </DashboardCard>
    </>
  );
}

export function ProfitCard(): React.JSX.Element {
  const router = useRouter();
  const tenant = useActiveTenant();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const read = useQuery({
    queryKey: [...workspaceKeys.reports(tenant), "income-monthly", bookId],
    staleTime: stale.overview,
    enabled: book.data !== undefined,
    queryFn: ({ signal }) => incomeStatementMonthly(1, bookId, { signal }),
  });
  const income = afterBook(book, read);
  const rows = income.data ?? [];
  return (
    <DashboardCard
      icon="reports"
      title="Profit and loss"
      subtitle={rows[0] ? monthWords(rows[0].month) : "This month"}
      loading={income.isLoading}
      failed={income.isError}
      onRetry={() => void income.refetch()}
      openLabel="View reports"
      onOpen={() => router.push("/reports" as never)}
    >
      {rows.length === 0 ? (
        <Quiet>No income or expenses this month</Quiet>
      ) : null}
      {rows.map((row) => (
        <View key={row.currency}>
          <Kv
            label="Income"
            value={
              <MoneyText amount={formatAmount(row.income, row.currency)} />
            }
          />
          <Kv
            label="Expenses"
            value={
              <MoneyText amount={formatAmount(row.expense, row.currency)} />
            }
          />
          <Kv
            label="Net profit"
            value={
              <MoneyText
                variant="strong"
                amount={formatAmount(row.net_profit, row.currency)}
              />
            }
          />
        </View>
      ))}
    </DashboardCard>
  );
}

export function CashFlow(): React.JSX.Element {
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
