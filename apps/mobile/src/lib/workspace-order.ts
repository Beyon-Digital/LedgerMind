//! Which workspaces the switcher shows first, and what a search keeps. The
//! AsyncStorage port of the web's `lib/workspace-order`.
//!
//! Pinned and recently opened workspaces are remembered on this device only,
//! as workspace ids. Sign-out removes them (`clearWorkspace`).

import AsyncStorage from "@react-native-async-storage/async-storage";
import type { TenantMapping } from "@finops/api-client";

const RECENT_KEY = "ledgermind.workspaces.recent";
const PINNED_KEY = "ledgermind.workspaces.pinned";
const RECENT_LIMIT = 8;

/** From this many workspaces the switcher offers search and pinning: with a
 * handful, a search box is only something more to look at. */
export const SEARCH_FROM = 7;

export interface WorkspaceOrder {
  pinned: string[];
  recent: string[];
}

async function read(key: string): Promise<string[]> {
  try {
    const parsed: unknown = JSON.parse(
      (await AsyncStorage.getItem(key)) ?? "[]",
    );
    return Array.isArray(parsed)
      ? parsed.filter((id): id is string => typeof id === "string")
      : [];
  } catch {
    return [];
  }
}

async function write(key: string, ids: string[]): Promise<void> {
  try {
    await AsyncStorage.setItem(key, JSON.stringify(ids));
  } catch {
    /* storage is unavailable: the order just is not remembered */
  }
}

/** Changes run one at a time, so two quick taps cannot lose one of them. */
let changes: Promise<unknown> = Promise.resolve();
function inTurn<T>(work: () => Promise<T>): Promise<T> {
  const next = changes.then(work, work);
  changes = next.catch(() => undefined);
  return next;
}

export function readWorkspaceOrder(): Promise<WorkspaceOrder> {
  return inTurn(async () => ({
    pinned: await read(PINNED_KEY),
    recent: await read(RECENT_KEY),
  }));
}

/** Pin or unpin; resolves to the new pinned list, newest pin last. */
export function togglePinned(tenantId: string): Promise<string[]> {
  return inTurn(async () => {
    const pinned = await read(PINNED_KEY);
    const next = pinned.includes(tenantId)
      ? pinned.filter((id) => id !== tenantId)
      : [...pinned, tenantId];
    await write(PINNED_KEY, next);
    return next;
  });
}

/** Remember that a workspace was opened, most recent first. */
export function recordOpened(tenantId: string): Promise<void> {
  return inTurn(async () => {
    const recent = await read(RECENT_KEY);
    const next = [tenantId, ...recent.filter((id) => id !== tenantId)];
    await write(RECENT_KEY, next.slice(0, RECENT_LIMIT));
  });
}

export function forgetWorkspaceOrder(): Promise<void> {
  return inTurn(async () => {
    for (const key of [RECENT_KEY, PINNED_KEY]) {
      try {
        await AsyncStorage.removeItem(key);
      } catch {
        /* ignore */
      }
    }
  });
}

export function workspaceLabel(mapping: TenantMapping): string {
  return mapping.label ?? mapping.name ?? mapping.tenant_id;
}

/** Every word of the search must appear in the name, in any order or case. */
export function matchesSearch(label: string, query: string): boolean {
  const name = label.toLocaleLowerCase();
  return query
    .toLocaleLowerCase()
    .split(/\s+/)
    .filter(Boolean)
    .every((word) => name.includes(word));
}

/** Pinned first (in the order they were pinned), then recently opened (newest
 * first), then the rest by name. A search narrows the list, never reorders
 * it. */
export function orderWorkspaces<T extends TenantMapping>(
  mappings: readonly T[],
  options: {
    query?: string;
    pinned?: readonly string[];
    recent?: readonly string[];
  } = {},
): T[] {
  const { query = "", pinned = [], recent = [] } = options;
  const rank = (mapping: T): [number, number] => {
    const pin = pinned.indexOf(mapping.tenant_id);
    if (pin >= 0) return [0, pin];
    const opened = recent.indexOf(mapping.tenant_id);
    if (opened >= 0) return [1, opened];
    return [2, 0];
  };
  return mappings
    .filter((mapping) => matchesSearch(workspaceLabel(mapping), query))
    .map((mapping) => ({ mapping, rank: rank(mapping) }))
    .sort(
      (a, b) =>
        a.rank[0] - b.rank[0] ||
        a.rank[1] - b.rank[1] ||
        workspaceLabel(a.mapping).localeCompare(workspaceLabel(b.mapping)),
    )
    .map(({ mapping }) => mapping);
}
