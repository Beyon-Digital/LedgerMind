//! Today (ADR-0017): what needs the person, as four checks, and the streak of
//! days they were all clear. A check whose read has not answered is shown as
//! such and never counted as done, so a day closes only when all four are known
//! and clear.

import {
  dayKey,
  isMoneyString,
  scaledMoney,
  todayChecks,
  todayProgress,
  type Streak,
  type TodayCheck,
  type TodayCheckId,
  type TodayInput,
} from "@finops/api-client";

import { useNeedsYouCount } from "../../lib/needs-you-hooks";
import { useActiveTenant } from "../../lib/ui-hooks";
import type { AccountSummary, StatusTotal } from "../lists/api";
import { bankHref, useAccountSummaries, useStatusTotals } from "./homeReads";
import { useStreak } from "./streak";

/** Every check there is, in order, with its name: all of them, as if clear. */
const ALL_CHECKS = todayChecks({
  needsYou: 0,
  bankToReview: 0,
  overdueInvoices: 0,
  overdueBills: 0,
});

interface Read<T> {
  data: T | undefined;
  isError: boolean;
}

/** `null` until the latest read has answered. */
function countOf<T>(read: Read<T>, count: (data: T) => number): number | null {
  return read.data === undefined || read.isError ? null : count(read.data);
}

const overdue = (totals: StatusTotal[]) =>
  totals.reduce((sum, row) => (row.bucket === "OVERDUE" ? sum + row.count : sum), 0);

const toReview = (accounts: AccountSummary[]) =>
  accounts.reduce((sum, account) => sum + account.to_review_count, 0);

/** Whether the books hold anything yet: an invoice or a bill, or a bank balance
 * that is not zero. An empty workspace is clear, but earns no streak. */
function hasActivity(
  accounts: AccountSummary[] | undefined,
  ...totals: (StatusTotal[] | undefined)[]
): boolean {
  return (
    totals.some((rows) => rows?.some((row) => row.count > 0)) ||
    (accounts ?? []).some(
      ({ book_balance: balance }) =>
        balance !== null && isMoneyString(balance) && scaledMoney(balance) !== 0n,
    )
  );
}

/** The page that clears a check. */
function hrefFor(id: TodayCheckId, done: boolean, accounts: AccountSummary[]): string {
  if (id === "inbox") return "/app/tasks";
  if (id === "bank") return bankHref(accounts);
  const list = id === "collect" ? "/app/money/incoming" : "/app/money/bills";
  return done ? list : `${list}?status=OVERDUE`;
}

export interface TodayRow {
  id: TodayCheckId;
  name: string;
  /** Absent until its read has answered. */
  check: TodayCheck | undefined;
  href: string;
  failed: boolean;
  retry: () => void;
}

export interface Today {
  rows: TodayRow[];
  done: number;
  total: number;
  /** Reads not answered yet, and reads that failed. */
  waiting: number;
  failed: number;
  allClear: boolean;
  /** Days in a row, and the stored record behind them. */
  days: number;
  record: Streak;
}

export function useToday(): Today {
  const tenant = useActiveTenant();
  const needs = useNeedsYouCount();
  const accounts = useAccountSummaries();
  const invoices = useStatusTotals("INVOICE");
  const bills = useStatusTotals("BILL");
  const reads = { inbox: needs, bank: accounts, collect: invoices, pay: bills };

  const input: TodayInput = {
    needsYou: countOf(needs, (page) => page.count),
    bankToReview: countOf(accounts, toReview),
    overdueInvoices: countOf(invoices, overdue),
    overdueBills: countOf(bills, overdue),
  };
  const checks = todayChecks(input);
  const { done, allClear } = todayProgress(checks);
  const total = ALL_CHECKS.length;
  const failed = ALL_CHECKS.filter((check) => reads[check.id].isError).length;

  // The streak counts only a workspace in use, read today and not being read
  // again.
  const today = dayKey(new Date());
  const fresh = Object.values(reads).every(
    (read) => !read.isFetching && dayKey(new Date(read.dataUpdatedAt)) === today,
  );
  const earned = allClear && fresh && hasActivity(accounts.data, invoices.data, bills.data);
  const { days, record } = useStreak(tenant, earned);

  const rows = ALL_CHECKS.map(({ id, name }) => {
    const check = checks.find((entry) => entry.id === id);
    return {
      id,
      name,
      check,
      href: hrefFor(id, check?.done ?? false, accounts.data ?? []),
      failed: reads[id].isError,
      retry: () => void reads[id].refetch(),
    };
  });

  return {
    rows,
    done,
    total,
    waiting: total - checks.length - failed,
    failed,
    allClear,
    days,
    record,
  };
}
