//! Which workspaces the switcher shows first, and what a search keeps.
//!
//! Pinned and recently opened workspaces are remembered on this device only,
//! as workspace ids. Sign-out removes them (`clearWorkspace`).

import type { TenantMapping } from "@finops/api-client";

const RECENT_KEY = "ledgermind.workspaces.recent";
const PINNED_KEY = "ledgermind.workspaces.pinned";
const RECENT_LIMIT = 8;

/** From this many workspaces the switcher offers search and pinning: with a
 * handful, a search box is only something more to look at. */
export const SEARCH_FROM = 7;

function read(key: string): string[] {
  try {
    const parsed: unknown = JSON.parse(localStorage.getItem(key) ?? "[]");
    return Array.isArray(parsed) ? parsed.filter((id) => typeof id === "string") : [];
  } catch {
    return [];
  }
}

function write(key: string, ids: string[]): void {
  try {
    localStorage.setItem(key, JSON.stringify(ids));
  } catch {
    /* storage is unavailable: the order just is not remembered */
  }
}

export function pinnedWorkspaces(): string[] {
  return read(PINNED_KEY);
}

export function recentWorkspaces(): string[] {
  return read(RECENT_KEY);
}

/** Pin or unpin; returns the new pinned list, newest pin last. */
export function togglePinned(tenantId: string): string[] {
  const pinned = pinnedWorkspaces();
  const next = pinned.includes(tenantId)
    ? pinned.filter((id) => id !== tenantId)
    : [...pinned, tenantId];
  write(PINNED_KEY, next);
  return next;
}

/** Remember that a workspace was opened, most recent first. */
export function recordOpened(tenantId: string): void {
  const next = [tenantId, ...recentWorkspaces().filter((id) => id !== tenantId)];
  write(RECENT_KEY, next.slice(0, RECENT_LIMIT));
}

export function forgetWorkspaceOrder(): void {
  try {
    localStorage.removeItem(RECENT_KEY);
    localStorage.removeItem(PINNED_KEY);
  } catch {
    /* ignore */
  }
}

export function workspaceLabel(mapping: TenantMapping): string {
  return mapping.label ?? mapping.name ?? mapping.tenant_id;
}

/** Every word of the search must appear in the name, in any order or case. */
function matches(label: string, query: string): boolean {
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
export function orderWorkspaces(
  mappings: readonly TenantMapping[],
  options: { query?: string; pinned?: readonly string[]; recent?: readonly string[] } = {},
): TenantMapping[] {
  const { query = "", pinned = [], recent = [] } = options;
  const rank = (mapping: TenantMapping): [number, number] => {
    const pin = pinned.indexOf(mapping.tenant_id);
    if (pin >= 0) return [0, pin];
    const opened = recent.indexOf(mapping.tenant_id);
    if (opened >= 0) return [1, opened];
    return [2, 0];
  };
  return mappings
    .filter((mapping) => matches(workspaceLabel(mapping), query))
    .map((mapping) => ({ mapping, rank: rank(mapping) }))
    .sort(
      (a, b) =>
        a.rank[0] - b.rank[0] ||
        a.rank[1] - b.rank[1] ||
        workspaceLabel(a.mapping).localeCompare(workspaceLabel(b.mapping)),
    )
    .map(({ mapping }) => mapping);
}
