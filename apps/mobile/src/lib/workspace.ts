/**
 * Active-workspace context — AsyncStorage-backed port of the web
 * `active-workspace` module. Same semantics: every tenant-scoped REST call
 * carries the explicitly active workspace as `x-tenant-id`; switches abort
 * in-flight scoped requests and bump the epoch.
 */

import AsyncStorage from "@react-native-async-storage/async-storage";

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

export interface WorkspaceChange {
  switched: boolean;
  sessionEnded: boolean;
}

let current: WorkspaceRef | null = null;
let epoch = 0;
let persistedChoice: string | null = null;
const listeners = new Set<(change: WorkspaceChange) => void>();
const inFlight = new Set<AbortController>();
let knownMappings: TenantMappingLike[] = [];

/** Hydrate the persisted choice from AsyncStorage — call once at boot. */
export async function hydrateWorkspace(): Promise<void> {
  try {
    persistedChoice = await AsyncStorage.getItem(CHOICE_KEY);
  } catch {
    persistedChoice = null;
  }
}

function persistChoice(tenantId: string): void {
  persistedChoice = tenantId;
  void AsyncStorage.setItem(CHOICE_KEY, tenantId).catch(() => undefined);
}

function labelOf(mapping: TenantMappingLike | undefined): string {
  return mapping?.label ?? mapping?.name ?? "Workspace";
}

export function activeTenantId(): string | null {
  return current?.tenant_id ?? null;
}

export function workspaceEpoch(): number {
  return epoch;
}

export function registerRequestController(controller: AbortController): void {
  inFlight.add(controller);
}

export function releaseRequestController(controller: AbortController): void {
  inFlight.delete(controller);
}

export function activeWorkspace(): WorkspaceRef | null {
  return current;
}

export function onWorkspaceChange(listener: (change: WorkspaceChange) => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function resolveActiveWorkspace(payload: TenantsResponseLike): WorkspaceRef | null {
  const mappings = payload.tenant_mappings ?? [];
  knownMappings = mappings;
  if (mappings.length === 0) {
    current = null;
    return null;
  }
  const chosen = persistedChoice;
  const serverActive = payload.active_tenant_context;
  const selected =
    mappings.find((m) => m.tenant_id === chosen) ??
    mappings.find((m) => m.tenant_id === serverActive) ??
    mappings[0];
  if (!selected) return null;
  if (selected.tenant_id !== chosen) persistChoice(selected.tenant_id);
  const switched = current !== null && current.tenant_id !== selected.tenant_id;
  const firstResolve = current === null;
  current = { tenant_id: selected.tenant_id, label: labelOf(selected) };
  if (switched || firstResolve) bump(switched);
  return current;
}

export function selectWorkspace(tenantId: string): void {
  if (current?.tenant_id === tenantId) return;
  persistChoice(tenantId);
  const mapping = knownMappings.find((m) => m.tenant_id === tenantId);
  current = { tenant_id: tenantId, label: mapping ? labelOf(mapping) : "Workspace" };
  bump(true);
}

export function clearWorkspace(): void {
  current = null;
  knownMappings = [];
  persistedChoice = null;
  void AsyncStorage.removeItem(CHOICE_KEY).catch(() => undefined);
  bump(true, true);
}

function bump(abort: boolean, sessionEnded = false): void {
  epoch += 1;
  if (abort) {
    for (const controller of inFlight) controller.abort();
    inFlight.clear();
  }
  for (const listener of listeners) listener({ switched: abort, sessionEnded });
}
