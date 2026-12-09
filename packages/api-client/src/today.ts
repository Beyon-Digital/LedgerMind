/**
 * The "Today" ring and its streak (ADR-0017), shared so the phone and the web
 * always agree. Pure: callers pass in what the server said.
 */
import { scaledMoney } from "./money";

export type TodayCheckId = "inbox" | "bank" | "collect" | "pay";

export interface TodayInput {
  /** `null` while a read has not answered: unknown is never counted as done. */
  needsYou: number | null;
  bankToReview: number | null;
  overdueInvoices: number | null;
  overdueBills: number | null;
}

export interface TodayCheck {
  id: TodayCheckId;
  name: string;
  /** Its state in words, e.g. "All clear" or "3 overdue". */
  state: string;
  done: boolean;
}

const CHECKS: {
  id: TodayCheckId;
  name: string;
  count: keyof TodayInput;
  left: (n: number) => string;
}[] = [
  {
    id: "inbox",
    name: "Inbox",
    count: "needsYou",
    left: (n) => `${n} to decide`,
  },
  {
    id: "bank",
    name: "Bank",
    count: "bankToReview",
    left: (n) => `${n} to review`,
  },
  {
    id: "collect",
    name: "To collect",
    count: "overdueInvoices",
    left: (n) => `${n} overdue`,
  },
  {
    id: "pay",
    name: "To pay",
    count: "overdueBills",
    left: (n) => `${n} overdue`,
  },
];

export function todayChecks(input: TodayInput): TodayCheck[] {
  return CHECKS.flatMap((check) => {
    const count = input[check.count];
    if (count === null) return [];
    return [
      {
        id: check.id,
        name: check.name,
        state: count === 0 ? "All clear" : check.left(count),
        done: count === 0,
      },
    ];
  });
}

export function todayProgress(checks: TodayCheck[]): {
  done: number;
  total: number;
  allClear: boolean;
} {
  const done = checks.filter((check) => check.done).length;
  return {
    done,
    total: checks.length,
    // Closed only when every check is known, and every one is done.
    allClear: checks.length === CHECKS.length && done === checks.length,
  };
}

export interface Streak {
  days: number;
  /** The last day the ring was closed, as `YYYY-MM-DD` local time. */
  lastClear: string | null;
}

export const NO_STREAK: Streak = { days: 0, lastClear: null };

export function dayKey(date: Date): string {
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
}

function dayBefore(day: string): string {
  const [year, month, date] = day.split("-").map(Number);
  return dayKey(new Date(year!, month! - 1, date! - 1));
}

/** The streak after seeing today's ring. Only closing it changes anything: a
 * day not yet closed does not end a streak until it has passed. */
export function recordDay(
  streak: Streak,
  today: string,
  allClear: boolean,
): Streak {
  if (!allClear || streak.lastClear === today) return streak;
  return {
    days: streak.lastClear === dayBefore(today) ? streak.days + 1 : 1,
    lastClear: today,
  };
}

/** The streak still standing today: closed today or yesterday. */
export function liveStreak(streak: Streak, today: string): number {
  return streak.lastClear === today || streak.lastClear === dayBefore(today)
    ? streak.days
    : 0;
}

/** The last seven days, oldest first, marking those inside the current run. Only
 * what the stored streak proves: earlier runs are not remembered. */
export function streakWeek(
  streak: Streak,
  today: string,
): { day: string; clear: boolean }[] {
  const days = [today];
  while (days.length < 7) days.unshift(dayBefore(days[0]!));
  const run = new Set<string>();
  if (streak.lastClear && liveStreak(streak, today) > 0) {
    let day = streak.lastClear;
    for (let i = 0; i < Math.min(streak.days, 7); i += 1) {
      run.add(day);
      day = dayBefore(day);
    }
  }
  return days.map((day) => ({ day, clear: run.has(day) }));
}

/** How long a bar is against the largest, 0 to 1. For drawing only: the exact
 * figure is always written beside it. */
export function moneyShare(amount: string, largest: string): number {
  const abs = (value: string) => {
    const scaled = scaledMoney(value);
    return scaled < 0n ? -scaled : scaled;
  };
  const max = abs(largest);
  if (max === 0n) return 0;
  const share = Number((abs(amount) * 10_000n) / max) / 10_000;
  return Math.min(1, share);
}
