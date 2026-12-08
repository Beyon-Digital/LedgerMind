//! The money cards of Home (requirement 2.1): bank accounts, invoices owed to
//! you, bills to pay, profit and loss, and six months of cash in and out. Every
//! amount is the server's exact text (requirement 2.4).

import React from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";
import { useQuery } from "@tanstack/react-query";
import {
  formatAmount,
  moneyShare,
  scaledMoney,
  sumMoney,
} from "@finops/api-client";
import {
  CashFlowCard,
  ListRow,
  MoneyText,
  MonthBars,
  NText,
  SplitBar,
  useTheme,
  type SplitTone,
} from "@finops/ui-native";

import { afterBook } from "../../lib/after-book";
import { usePrimaryBook } from "../../lib/finance";
import { stale, workspaceKeys } from "../../lib/query";
import {
  cashFlowMonthly,
  incomeStatementMonthly,
  type DisplayStatus,
  type IncomeMonth,
  type StatusTotal,
} from "../../lib/standard";
import { useBankSummaries } from "../../lib/standard-hooks";
import { useStatusTotals } from "../../lib/today-hooks";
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

const OWED: {
  bucket: DisplayStatus;
  name: string;
  tone: SplitTone;
}[] = [
  { bucket: "OVERDUE", name: "Overdue", tone: "danger" },
  { bucket: "AWAITING_PAYMENT", name: "Not due yet", tone: "strong" },
  { bucket: "AWAITING_APPROVAL", name: "To approve", tone: "muted" },
  { bucket: "DRAFT", name: "Draft", tone: "muted" },
];

/** One bar per currency: amounts in different currencies are never added. */
function Owed({
  rows,
  none,
}: {
  rows: StatusTotal[];
  none: string;
}): React.JSX.Element {
  const live = rows.filter(
    (row) => row.count > 0 && OWED.some((part) => part.bucket === row.bucket),
  );
  if (live.length === 0) return <Quiet>{none}</Quiet>;
  return (
    <View style={{ gap: 16 }}>
      {[...new Set(live.map((row) => row.currency))].map((currency) => {
        const mine = live.filter((row) => row.currency === currency);
        const whole = mine.reduce(
          (sum, row) => sum + scaledMoney(row.total),
          0n,
        );
        // What is actually owed: drafts and unapproved documents are not, yet.
        const owed = mine.filter(
          (row) =>
            row.bucket === "OVERDUE" || row.bucket === "AWAITING_PAYMENT",
        );
        return (
          <View key={currency} style={{ gap: 10 }}>
            {owed.length > 0 ? (
              <MoneyText
                variant="display"
                amount={formatAmount(
                  sumMoney(owed.map((row) => row.total)).replace(/,/g, ""),
                  currency,
                )}
              />
            ) : null}
            <SplitBar
              segments={OWED.flatMap((part) => {
                const row = mine.find((r) => r.bucket === part.bucket);
                if (!row) return [];
                return [
                  {
                    key: part.bucket,
                    name: `${part.name} · ${row.count}`,
                    share:
                      whole > 0n
                        ? Number((scaledMoney(row.total) * 1000n) / whole) /
                          1000
                        : 0,
                    text: formatAmount(row.total, currency),
                    tone: part.tone,
                  },
                ];
              })}
            />
          </View>
        );
      })}
    </View>
  );
}

export function OwedCards(): React.JSX.Element {
  const router = useRouter();
  const invoices = useStatusTotals("INVOICE");
  const bills = useStatusTotals("BILL");
  return (
    <>
      <DashboardCard
        icon="money-in"
        title="Money owed to you"
        loading={invoices.isLoading}
        failed={invoices.isError}
        onRetry={() => void invoices.refetch()}
        openLabel="View invoices"
        onOpen={() => router.push("/money/incoming" as never)}
      >
        <Owed rows={invoices.data ?? []} none="Nothing owed to you" />
      </DashboardCard>
      <DashboardCard
        icon="money-out"
        title="Bills to pay"
        loading={bills.isLoading}
        failed={bills.isError}
        onRetry={() => void bills.refetch()}
        openLabel="View bills"
        onOpen={() => router.push("/money/bills" as never)}
      >
        <Owed rows={bills.data ?? []} none="Nothing to pay" />
      </DashboardCard>
    </>
  );
}

const PROFIT_MONTHS = 6;

export function ProfitCard(): React.JSX.Element {
  const router = useRouter();
  const tenant = useActiveTenant();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const read = useQuery({
    queryKey: [...workspaceKeys.reports(tenant), "income-monthly", bookId],
    staleTime: stale.overview,
    enabled: book.data !== undefined,
    queryFn: ({ signal }) =>
      incomeStatementMonthly(PROFIT_MONTHS, bookId, { signal }),
  });
  const income = afterBook(book, read);
  const rows = income.data ?? [];
  const moved = rows.some((row) => scaledMoney(row.net_profit) !== 0n);
  return (
    <DashboardCard
      icon="reports"
      title="Profit this month"
      subtitle={`Last ${PROFIT_MONTHS} months`}
      loading={income.isLoading}
      failed={income.isError}
      onRetry={() => void income.refetch()}
      openLabel="View reports"
      onOpen={() => router.push("/reports" as never)}
    >
      {!moved ? <Quiet>No profit or loss yet</Quiet> : null}
      {(moved ? [...new Set(rows.map((row) => row.currency))] : []).map(
        (currency) => (
          <ProfitChart
            key={currency}
            rows={rows.filter((row) => row.currency === currency)}
          />
        ),
      )}
    </DashboardCard>
  );
}

/** The latest month's figure, large, over its months. */
function ProfitChart({ rows }: { rows: IncomeMonth[] }): React.JSX.Element {
  const { colors } = useTheme();
  const latest = rows[rows.length - 1]!;
  const loss = scaledMoney(latest.net_profit) < 0n;
  const largest = rows.reduce(
    (best, row) =>
      moneyShare(row.net_profit, best) >= 1 ? row.net_profit : best,
    latest.net_profit,
  );
  return (
    <View style={{ gap: 14 }}>
      <View>
        <MoneyText
          variant="display"
          color={loss ? colors.dangerDefault : colors.textPrimary}
          amount={formatAmount(latest.net_profit, latest.currency)}
        />
        <NText variant="small" color={colors.textSecondary}>
          {`Net ${loss ? "loss" : "profit"} · ${monthWords(latest.month)}`}
        </NText>
      </View>
      <MonthBars
        bars={rows.map((row) => {
          const negative = scaledMoney(row.net_profit) < 0n;
          return {
            key: row.month,
            month: monthWords(row.month).split(" ")[0]!,
            share: moneyShare(row.net_profit, largest),
            negative,
            words: `${monthWords(row.month)}: ${negative ? "loss" : "profit"} ${formatAmount(row.net_profit, row.currency)}`,
          };
        })}
      />
    </View>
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
