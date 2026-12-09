//! The streak of days the Today ring was closed (ADR-0017), kept on this device,
//! one per workspace. Storage that is blocked or holds nonsense reads as no
//! streak: Home never fails over it.

import { useEffect } from "react";
import { NO_STREAK, dayKey, liveStreak, recordDay, type Streak } from "@finops/api-client";

export const streakKey = (tenant: string) => `ledgermind.today-streak.${tenant}`;

export function readStreak(tenant: string): Streak {
  try {
    const raw = window.localStorage.getItem(streakKey(tenant));
    const value = JSON.parse(raw ?? "null") as Partial<Streak> | null;
    return value &&
      Number.isInteger(value.days) &&
      value.days! > 0 &&
      typeof value.lastClear === "string"
      ? { days: value.days!, lastClear: value.lastClear }
      : NO_STREAK;
  } catch {
    return NO_STREAK;
  }
}

function saveStreak(tenant: string, streak: Streak): void {
  try {
    window.localStorage.setItem(streakKey(tenant), JSON.stringify(streak));
  } catch {
    // Private browsing or a full quota: the streak is simply not kept.
  }
}

/** The streak still standing, counting today once the ring is closed: its days,
 * and the record the week's dots are drawn from. */
export function useStreak(tenant: string, closed: boolean): { days: number; record: Streak } {
  const today = dayKey(new Date());
  const record = recordDay(readStreak(tenant), today, closed);
  useEffect(() => {
    if (closed) saveStreak(tenant, recordDay(readStreak(tenant), today, true));
  }, [tenant, today, closed]);
  return { days: liveStreak(record, today), record };
}
