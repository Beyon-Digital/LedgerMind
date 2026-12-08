//! What the Today ring is made of, from the reads Home already shows, and the
//! streak kept on this phone per workspace. Mirrors the web hooks.

import { useEffect, useState } from "react";
import AsyncStorage from "@react-native-async-storage/async-storage";
import { useQuery } from "@tanstack/react-query";
import {
  NO_STREAK,
  dayKey,
  liveStreak,
  recordDay,
  scaledMoney,
  todayChecks,
  todayProgress,
  type Streak,
} from "@finops/api-client";

import { afterBook } from "./after-book";
import { usePrimaryBook } from "./finance";
import { useNeedsYouPreview } from "./needs-you-hooks";
import { stale, workspaceKeys } from "./query";
import { statusTotals, type DocumentKind, type StatusTotal } from "./standard";
import { useBankSummaries } from "./standard-hooks";
import { useActiveTenant } from "./ui-hooks";

export function useStatusTotals(kind: DocumentKind) {
  const tenant = useActiveTenant();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const totals = useQuery({
    queryKey: [...workspaceKeys.books(tenant), "status-totals", kind, bookId],
    staleTime: stale.overview,
    enabled: book.data !== undefined,
    queryFn: ({ signal }) => statusTotals(kind, bookId, { signal }),
  });
  return afterBook(book, totals);
}

const overdue = (rows: StatusTotal[] | undefined): number | null =>
  rows
    ? rows
        .filter((row) => row.bucket === "OVERDUE")
        .reduce((sum, row) => sum + row.count, 0)
    : null;

const streakKey = (tenant: string) => `ledgermind.streak.${tenant}`;

function parseStreak(raw: string | null): Streak {
  try {
    const kept = JSON.parse(raw ?? "null") as Partial<Streak> | null;
    return typeof kept?.days === "number" && typeof kept.lastClear === "string"
      ? { days: kept.days, lastClear: kept.lastClear }
      : NO_STREAK;
  } catch {
    return NO_STREAK;
  }
}

function useStreak(earned: boolean): number {
  const tenant = useActiveTenant() ?? "";
  const [kept, setKept] = useState<{ tenant: string; streak: Streak }>();
  const today = dayKey(new Date());

  useEffect(() => {
    let live = true;
    void AsyncStorage.getItem(streakKey(tenant))
      .catch(() => null)
      .then((raw) => {
        if (live) setKept({ tenant, streak: parseStreak(raw) });
      });
    return () => {
      live = false;
    };
  }, [tenant]);

  // Never carry one workspace's streak into another.
  const streak = kept?.tenant === tenant ? kept.streak : null;

  useEffect(() => {
    if (!streak || !earned) return;
    const next = recordDay(streak, today, true);
    if (next === streak) return;
    setKept({ tenant, streak: next });
    void AsyncStorage.setItem(streakKey(tenant), JSON.stringify(next)).catch(
      () => undefined,
    );
  }, [streak, earned, today, tenant]);

  return streak ? liveStreak(streak, today) : 0;
}

export function useToday() {
  const needs = useNeedsYouPreview();
  const banks = useBankSummaries();
  const invoices = useStatusTotals("INVOICE");
  const bills = useStatusTotals("BILL");

  const checks = todayChecks({
    needsYou: needs.loading || needs.failed ? null : needs.count,
    bankToReview: banks.data
      ? banks.data.reduce((sum, bank) => sum + bank.to_review_count, 0)
      : null,
    overdueInvoices: overdue(invoices.data),
    overdueBills: overdue(bills.data),
  });
  const progress = todayProgress(checks);
  // An empty workspace is clear by default; that earns nothing. A bank account
  // sitting at zero is still empty.
  const active = Boolean(
    invoices.data?.length ||
      bills.data?.length ||
      banks.data?.some((bank) => scaledMoney(bank.book_balance) !== 0n),
  );
  const streak = useStreak(progress.allClear && active);

  return {
    checks,
    ...progress,
    streak,
    loading:
      needs.loading || banks.isLoading || invoices.isLoading || bills.isLoading,
    failed: needs.failed || banks.isError || invoices.isError || bills.isError,
    retry: () => {
      needs.retry();
      void banks.refetch();
      void invoices.refetch();
      void bills.refetch();
    },
  };
}
