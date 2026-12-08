//! The streak kept on this phone, per workspace. One copy shared by every screen,
//! so Home's header and the Today sheet can never disagree.

import { useEffect, useSyncExternalStore } from "react";
import AsyncStorage from "@react-native-async-storage/async-storage";
import {
  NO_STREAK,
  dayKey,
  liveStreak,
  recordDay,
  type Streak,
} from "@finops/api-client";

import { useActiveTenant } from "./ui-hooks";

const kept = new Map<string, Streak>();
const listeners = new Set<() => void>();
const key = (tenant: string) => `ledgermind.streak.${tenant}`;

function keep(tenant: string, streak: Streak): void {
  kept.set(tenant, streak);
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

function parse(raw: string | null): Streak {
  try {
    const value = JSON.parse(raw ?? "null") as Partial<Streak> | null;
    return typeof value?.days === "number" &&
      typeof value.lastClear === "string"
      ? { days: value.days, lastClear: value.lastClear }
      : NO_STREAK;
  } catch {
    return NO_STREAK;
  }
}

async function load(tenant: string): Promise<void> {
  const raw = await AsyncStorage.getItem(key(tenant)).catch(() => null);
  if (!kept.has(tenant)) keep(tenant, parse(raw));
}

/** `earned` records today as a clear day. */
export function useStreak(earned: boolean): { days: number; kept: Streak } {
  const tenant = useActiveTenant();
  const streak = useSyncExternalStore(
    subscribe,
    () => kept.get(tenant) ?? null,
    () => null,
  );
  const today = dayKey(new Date());

  useEffect(() => {
    if (!kept.has(tenant)) void load(tenant);
  }, [tenant]);

  useEffect(() => {
    if (!streak || !earned) return;
    const next = recordDay(streak, today, true);
    if (next === streak) return;
    keep(tenant, next);
    void AsyncStorage.setItem(key(tenant), JSON.stringify(next)).catch(
      () => undefined,
    );
  }, [streak, earned, today, tenant]);

  return {
    days: streak ? liveStreak(streak, today) : 0,
    kept: streak ?? NO_STREAK,
  };
}
