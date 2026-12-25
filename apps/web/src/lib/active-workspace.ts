/**
 * Active-workspace context.
 *
 * Every tenant-scoped REST call carries the EXPLICITLY active workspace as
 * `x-tenant-id` — never an implicit first-membership guess. The choice is a
 * localStorage-persisted tenant_id validated against the member list on each
 * refresh; a stale/missing choice falls back to the server's active context
 * (which defaults to the first mapping) and is then re-persisted.
 */

import { forgetListViews } from "./list-views";
import { forgetPayWays } from "./pay-way";
import { forgetWorkspaceOrder } from "./workspace-order";

export interface WorkspaceRef {
  tenant_id: string;
  label: string;
}

const CHOICE_KEY = "ledgermind.active_tenant_id";

interface TenantMappingLike {
  tenant_id: string;
  label?: string;
  name?: string;
}

interface TenantsResponseLike {
  tenant_mappings: TenantMappingLike[];
  active_tenant_context?: string;
}

/** What changed, delivered to `onWorkspaceChange` listeners. */
export interface WorkspaceChange {
  /** Tenant data changed (switch or sign-out) — tenant caches must wipe.
   * False on the first-ever resolve (nothing cached yet — and the tenants
   * fetch itself must not cancel its own query). */
  switched: boolean;
  /** The login session ended — session-scoped caches wipe too. */
  sessionEnded: boolean;
}

/** Label shown until the membership list names the restored workspace. */
const UNNAMED = "Workspace";

let current: WorkspaceRef | null = null;
let epoch = 0;
const listeners = new Set<(change: WorkspaceChange) => void>();
const inFlight = new Set<AbortController>();
/** Last membership payload — lets a switch resolve the new label instantly
 * (no waiting on a refetch) and keeps `activeWorkspace()` always live. */
let knownMappings: TenantMappingLike[] = [];

function readChoice(): string | null {
  try {
    return localStorage.getItem(CHOICE_KEY);
  } catch {
    return null;
  }
}

function persistChoice(tenantId: string): void {
  try {
    localStorage.setItem(CHOICE_KEY, tenantId);
  } catch {
    /* private mode — the in-memory ref still holds */
  }
}

function labelOf(mapping: TenantMappingLike | undefined): string {
  return mapping?.label ?? mapping?.name ?? UNNAMED;
}

/**
 * Make the choice stored in this browser the active workspace, before the
 * membership list is read. Runs when the module loads, so every request after
 * a page load carries `x-tenant-id`: without it the server answers from the
 * caller's oldest membership, which for someone in several workspaces can be
 * the wrong books. A choice that is no longer a membership is refused by the
 * server and replaced by `resolveActiveWorkspace`.
 */
export function hydrateWorkspace(): void {
  if (current !== null) return;
  const chosen = readChoice();
  if (chosen) current = { tenant_id: chosen, label: UNNAMED };
}
hydrateWorkspace();

/** The tenant_id currently attached to scoped requests (null until resolved). */
export function activeTenantId(): string | null {
  return current?.tenant_id ?? null;
}

/** The workspace epoch — bumps on every switch (cache keys / abort triggers). */
export function workspaceEpoch(): number {
  return epoch;
}

/**
 * Register an in-flight request controller — aborted on workspace switch so
 * no request resolved under tenant A can land in tenant B's UI.
 */
export function registerRequestController(controller: AbortController): void {
  inFlight.add(controller);
}

export function releaseRequestController(controller: AbortController): void {
  inFlight.delete(controller);
}

/** The resolved workspace — LIVE: re-evaluated on every switch, so labels
 * read through it never lag the active tenant (unlike a cached snapshot). */
export function activeWorkspace(): WorkspaceRef | null {
  return current;
}

/** Subscribe to workspace changes; returns the unsubscribe. The callback
 * receives a {@link WorkspaceChange} describing the transition. */
export function onWorkspaceChange(listener: (change: WorkspaceChange) => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/**
 * Resolve the active workspace from a tenants payload: the persisted choice
 * wins when it's still a member; otherwise the server's active context (or
 * the first mapping) becomes the choice — and is persisted so subsequent
 * requests carry an EXPLICIT id, not a first-membership accident.
 */
export function resolveActiveWorkspace(payload: TenantsResponseLike): WorkspaceRef | null {
  const mappings = payload.tenant_mappings ?? [];
  knownMappings = mappings;
  if (mappings.length === 0) {
    current = null;
    return null;
  }
  const chosen = readChoice();
  const serverActive = payload.active_tenant_context;
  const selected =
    mappings.find((m) => m.tenant_id === chosen) ??
    mappings.find((m) => m.tenant_id === serverActive) ??
    mappings[0];
  if (!selected) return null;
  if (selected.tenant_id !== chosen) persistChoice(selected.tenant_id);
  // A SWITCH (a previously resolved tenant changes) aborts in-flight scoped
  // requests; the first-ever resolution only bumps the epoch so listeners
  // reload with the header now available.
  const switched = current !== null && current.tenant_id !== selected.tenant_id;
  const firstResolve = current === null;
  const renamed = current !== null && current.label !== labelOf(selected);
  current = { tenant_id: selected.tenant_id, label: labelOf(selected) };
  if (switched || firstResolve) bump(switched);
  // A restored choice has no name until the list arrives: tell the screens
  // showing it, without starting a new epoch (the workspace did not change).
  else if (renamed) notify({ switched: false, sessionEnded: false });
  return current;
}

/** Switch the active workspace; a no-op on the same id. The new label
 * resolves from the last-known membership immediately. */
export function selectWorkspace(tenantId: string): void {
  if (current?.tenant_id === tenantId) return;
  persistChoice(tenantId);
  const mapping = knownMappings.find((m) => m.tenant_id === tenantId);
  current = { tenant_id: tenantId, label: mapping ? labelOf(mapping) : "Workspace" };
  bump(true);
}

/** Forget the active workspace entirely (sign-out) — ends the session scope
 * so membership data can never leak into the next login's caches. */
export function clearWorkspace(): void {
  current = null;
  knownMappings = [];
  try {
    localStorage.removeItem(CHOICE_KEY);
  } catch {
    /* ignore */
  }
  forgetWorkspaceOrder();
  forgetListViews();
  forgetPayWays();
  bump(true, /* sessionEnded */ true);
}

function bump(abort: boolean, sessionEnded = false): void {
  epoch += 1;
  if (abort) {
    for (const controller of inFlight) controller.abort();
    inFlight.clear();
  }
  notify({ switched: abort, sessionEnded });
}

function notify(change: WorkspaceChange): void {
  for (const listener of listeners) listener(change);
}
