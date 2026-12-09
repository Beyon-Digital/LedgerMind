//! "Frequent" in "+ New" (requirement 1.3): the three things this person starts
//! most in this workspace. Only counts are kept, on the device.

import AsyncStorage from "@react-native-async-storage/async-storage";

import { NEW_GROUPS, type NewItem } from "./nav";

export type NewUsage = Record<string, number>;

const FREQUENT = 3;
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
    // Frequent is a convenience: losing a count changes nothing else.
  }
}

/** Most used first; ties keep the menu's order. Unused entries never show. */
export function frequentNew(
  usage: NewUsage,
  items: readonly NewItem[] = NEW_GROUPS.flatMap((group) => group.items),
): NewItem[] {
  return items
    .filter((entry) => (usage[entry.id] ?? 0) > 0)
    .sort((a, b) => (usage[b.id] ?? 0) - (usage[a.id] ?? 0))
    .slice(0, FREQUENT);
}
