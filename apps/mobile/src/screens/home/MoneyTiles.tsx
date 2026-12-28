//! Home's four figures as bold tiles, each in its area's colour with a small
//! picture: the bank, what you are owed, what you owe and this month's profit.
//! Every amount is the server's exact text; amounts in different currencies are
//! never added together.

import React from "react";
import { StyleSheet, View } from "react-native";
import { useRouter } from "expo-router";
import { useQuery } from "@tanstack/react-query";
import {
  formatAmount,
  moneyShare,
  scaledMoney,
  sumMoney,
} from "@finops/api-client";
import type { AreaName } from "@finops/design-tokens";
import type { IconName } from "@finops/icons";
import {
  AreaFill,
  LedgerIcon,
  NText,
  PressableScale,
  Skeleton,
  haptic,
} from "@finops/ui-native";
import { radius } from "@finops/design-tokens";

import { afterBook } from "../../lib/after-book";
import { usePrimaryBook } from "../../lib/finance";
import { stale, workspaceKeys } from "../../lib/query";
import { incomeStatementMonthly, type StatusTotal } from "../../lib/standard";
import { useBankSummaries } from "../../lib/standard-hooks";
import { useStatusTotals } from "../../lib/today-hooks";
import { useActiveTenant } from "../../lib/ui-hooks";

const WHITE = "#ffffff";
const FAINT = "rgba(255,255,255,0.35)";
const MONTHS = 6;

/** Wire strings only: `sumMoney` groups thousands for display. */
const total = (amounts: string[]) => sumMoney(amounts).replace(/,/g, "");

/** The first currency's rows, and how many other currencies there are. */
function leading<T extends { currency: string }>(rows: T[]) {
  const currency = rows[0]?.currency;
  return {
    currency,
    rows: rows.filter((row) => row.currency === currency),
    others: new Set(rows.map((row) => row.currency)).size - 1,
  };
}

const also = (others: number) =>
  others > 0 ? ` · +${others} more currencies` : "";

function Tile({
  area,
  icon,
  name,
  figure,
  note,
  loading,
  failed,
  onRetry,
  route,
  children,
}: {
  area: AreaName;
  icon: IconName;
  name: string;
  figure: string;
  note: string;
  loading: boolean;
  failed: boolean;
  onRetry: () => void;
  route: string;
  children?: React.ReactNode;
}): React.JSX.Element {
  const router = useRouter();
  const shown = failed ? "—" : loading ? "Loading" : figure;
  const line = failed ? "Couldn’t load · tap to retry" : loading ? "" : note;
  return (
    <View style={styles.cell}>
      <PressableScale
        accessibilityRole="button"
        accessibilityLabel={[name, shown, line].filter(Boolean).join(", ")}
        onPress={() => {
          haptic.selection();
          if (failed) onRetry();
          else router.push(route as never);
        }}
        style={styles.tile}
      >
        <AreaFill area={area} />
        <View style={styles.head}>
          <View style={styles.badge}>
            <LedgerIcon name={icon} size={24} color={WHITE} />
          </View>
          <NText variant="label" color={WHITE} style={styles.name}>
            {name}
          </NText>
        </View>
        {loading && !failed ? (
          <Skeleton
            height={26}
            width="70%"
            radius="sm"
            style={styles.waiting}
          />
        ) : (
          <NText
            variant="title"
            color={WHITE}
            numberOfLines={1}
            adjustsFontSizeToFit
            minimumFontScale={0.45}
          >
            {shown}
          </NText>
        )}
        <View style={styles.picture}>
          {failed || loading ? null : children}
        </View>
        <NText variant="caption" color={WHITE} numberOfLines={2}>
          {line}
        </NText>
      </PressableScale>
    </View>
  );
}

/** Six small bars, the latest solid. */
function Spark({ shares }: { shares: number[] }): React.JSX.Element {
  return (
    <View style={styles.spark}>
      {shares.map((share, index) => (
        <View
          key={index}
          style={[
            styles.sparkBar,
            {
              height: `${Math.max(8, share * 100)}%`,
              backgroundColor: index === shares.length - 1 ? WHITE : FAINT,
            },
          ]}
        />
      ))}
    </View>
  );
}

/** One bar: the solid part is what is overdue. */
function Meter({ share }: { share: number }): React.JSX.Element {
  return (
    <View style={styles.meter}>
      <View style={[styles.meterFill, { width: `${share * 100}%` }]} />
    </View>
  );
}

function OwedTile({ side }: { side: "in" | "out" }): React.JSX.Element {
  const incoming = side === "in";
  const query = useStatusTotals(incoming ? "INVOICE" : "BILL");
  // Drafts and unapproved documents are not owed yet.
  const open = (query.data ?? []).filter(
    (row: StatusTotal) =>
      row.count > 0 &&
      (row.bucket === "OVERDUE" || row.bucket === "AWAITING_PAYMENT"),
  );
  const { currency, rows, others } = leading(open);
  const whole = total(rows.map((row) => row.total));
  const late = rows.filter((row) => row.bucket === "OVERDUE");
  const lateTotal = total(late.map((row) => row.total));
  const lateCount = late.reduce((sum, row) => sum + row.count, 0);
  return (
    <Tile
      area={incoming ? "sales" : "purchases"}
      icon={incoming ? "money-in" : "money-out"}
      name={incoming ? "Owed to you" : "To pay"}
      figure={currency ? formatAmount(whole, currency) : "Nothing"}
      note={
        !currency
          ? "All settled"
          : lateCount > 0
            ? `${formatAmount(lateTotal, currency)} overdue${also(others)}`
            : `None overdue${also(others)}`
      }
      loading={query.isLoading}
      failed={query.isError}
      onRetry={() => void query.refetch()}
      route={incoming ? "/money/incoming" : "/money/bills"}
    >
      {currency ? <Meter share={moneyShare(lateTotal, whole)} /> : null}
    </Tile>
  );
}

function BankTile(): React.JSX.Element {
  const query = useBankSummaries();
  const accounts = query.data ?? [];
  const { currency, rows, others } = leading(accounts);
  const review = accounts.reduce((sum, row) => sum + row.to_review_count, 0);
  return (
    <Tile
      area="banking"
      icon="bank"
      name="In the bank"
      figure={
        currency
          ? formatAmount(
              total(
                rows.flatMap((row) =>
                  row.book_balance ? [row.book_balance] : [],
                ),
              ),
              currency,
            )
          : "No accounts"
      }
      note={
        !currency
          ? "Add your bank"
          : `${review > 0 ? `${review} to review` : "All reviewed"}${also(others)}`
      }
      loading={query.isLoading}
      failed={query.isError}
      onRetry={() => void query.refetch()}
      route={review > 0 ? "/banking/review" : "/banking"}
    />
  );
}

function ProfitTile(): React.JSX.Element {
  const tenant = useActiveTenant();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const read = useQuery({
    queryKey: [...workspaceKeys.reports(tenant), "income-monthly", bookId],
    staleTime: stale.overview,
    enabled: book.data !== undefined,
    queryFn: ({ signal }) => incomeStatementMonthly(MONTHS, bookId, { signal }),
  });
  const income = afterBook(book, read);
  const { currency, rows } = leading(income.data ?? []);
  const latest = rows[rows.length - 1];
  const moved = rows.some((row) => scaledMoney(row.net_profit) !== 0n);
  const loss = latest ? scaledMoney(latest.net_profit) < 0n : false;
  const largest = rows.reduce(
    (best, row) =>
      moneyShare(row.net_profit, best) >= 1 ? row.net_profit : best,
    latest?.net_profit ?? "0",
  );
  return (
    <Tile
      area="accounting"
      icon="trend"
      name={loss ? "Loss" : "Profit"}
      figure={
        latest && currency
          ? formatAmount(latest.net_profit, currency)
          : "Nothing yet"
      }
      note={moved ? "This month" : "No income or expenses yet"}
      loading={income.isLoading}
      failed={income.isError}
      onRetry={() => void income.refetch()}
      route="/reports"
    >
      {moved ? (
        <Spark
          shares={rows.map((row) => moneyShare(row.net_profit, largest))}
        />
      ) : null}
    </Tile>
  );
}

export function MoneyTiles(): React.JSX.Element {
  return (
    <View style={styles.grid}>
      <BankTile />
      <ProfitTile />
      <OwedTile side="in" />
      <OwedTile side="out" />
    </View>
  );
}

const styles = StyleSheet.create({
  grid: { flexDirection: "row", flexWrap: "wrap", margin: -6 },
  cell: { width: "50%", padding: 6 },
  tile: {
    // As tall as its neighbour.
    flexGrow: 1,
    minHeight: 170,
    borderRadius: radius.card,
    overflow: "hidden",
    padding: 16,
    gap: 10,
  },
  head: { flexDirection: "row", alignItems: "center", gap: 8 },
  badge: {
    width: 40,
    height: 40,
    borderRadius: 14,
    alignItems: "center",
    justifyContent: "center",
    backgroundColor: "rgba(255,255,255,0.2)",
  },
  name: { flex: 1 },
  waiting: { backgroundColor: FAINT },
  // Grows from its own height: from nothing, a second line of the note is cut.
  picture: { flexGrow: 1, justifyContent: "flex-end", minHeight: 24 },
  spark: { flexDirection: "row", alignItems: "flex-end", gap: 4, height: 32 },
  sparkBar: { flex: 1, borderRadius: 3 },
  meter: {
    height: 10,
    borderRadius: 5,
    backgroundColor: FAINT,
    overflow: "hidden",
  },
  meterFill: { height: 10, borderRadius: 5, backgroundColor: WHITE },
});
