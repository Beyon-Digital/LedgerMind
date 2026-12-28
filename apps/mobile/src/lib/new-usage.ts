//! What Add offers first (requirement 1.3): the five most people need, with this
//! person's own habits in this workspace taking their places. Only counts are
//! kept, on the device.

import AsyncStorage from "@react-native-async-storage/async-storage";

import { COMMON_NEW, type NewItem } from "./nav";

export type NewUsage = Record<string, number>;

const FIRST = 5;
const key = (tenant: string) => `ledgermind.new_usage.${tenant}`;

export async function readNewUsage(tenant: string): Promise<NewUsage> {
  try {
    const raw = await AsyncStorage.getItem(key(tenant));
    const parsed: unknown = raw ? JSON.parse(raw) : {};
    return parsed && typeof parsed === "object" ? (parsed as NewUsage) : {};
  } catch {
    return {};
  }
}

export async function countNewUse(tenant: string, id: string): Promise<void> {
  const usage = await readNewUsage(tenant);
  usage[id] = (usage[id] ?? 0) + 1;
  try {
    await AsyncStorage.setItem(key(tenant), JSON.stringify(usage));
  } catch {
    // The order is a convenience: losing a count changes nothing else.
  }
}

/** The rows shown before "Everything else", never more than five: what the
 * person uses replaces the usual row they use least. The usual ones keep their
 * order, so a row is where it was last time. */
export function firstNew(
  usage: NewUsage,
  offered: readonly NewItem[],
): NewItem[] {
  const usual = COMMON_NEW.flatMap(
    (id) => offered.find((entry) => entry.id === id) ?? [],
  );
  const used = offered
    .filter((entry) => (usage[entry.id] ?? 0) > 0)
    .sort((a, b) => (usage[b.id] ?? 0) - (usage[a.id] ?? 0));
  const first = new Set([...new Set([...used, ...usual])].slice(0, FIRST));
  return [
    ...usual.filter((entry) => first.has(entry)),
    ...used.filter((entry) => first.has(entry) && !usual.includes(entry)),
  ];
}
