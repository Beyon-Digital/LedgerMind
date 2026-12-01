//! UX v2.0.1 lifecycle lane — workspace profile / preferences / access reads.
//!
//! `GET|PUT /api/v1/preferences` is the retained v1 settings surface; the
//! entity profile and the caller's capability scope come from the v2
//! context/meta reads. There is no membership-write API — roles render
//! read-only (see PR "Contract gaps").

import {
  financeV2,
  financeV2Api,
  requestJson,
  unwrapV2Read,
  type CallOptions,
  type JsonRecord,
  type JsonValue,
} from "@finops/api-client";

// ---------------------------------------------------------------------------
// Preferences — /api/v1/preferences (workspace:{read,write} scopes)
// ---------------------------------------------------------------------------

export interface WorkspacePreferences {
  base_currency: string;
  country: string;
  fiscal_year_start_month: number;
  business_type: string;
}

/** Server wire is FLAT (`#[serde(flatten)]` on the Rust struct) —
 * {base_currency,country,fiscal_year_start_month,business_type,version,
 * updated_at}, not a nested `preferences` object. */
export interface PreferenceView extends WorkspacePreferences {
  /** Optimistic-concurrency gate — PUT must echo it back. */
  version: number;
  updated_at: string;
}

export function getPreferences(options: CallOptions = {}): Promise<PreferenceView> {
  return requestJson<PreferenceView>("/api/v1/preferences", {}, options);
}

export function putPreferences(
  preferences: WorkspacePreferences,
  expectedVersion: number,
  options: CallOptions = {},
): Promise<PreferenceView> {
  return requestJson<PreferenceView>(
    "/api/v1/preferences",
    {
      method: "PUT",
      // deny_unknown_fields server-side — callers may pass a full
      // PreferenceView (with version/updated_at) as the draft; strip it.
      body: JSON.stringify({
        base_currency: preferences.base_currency,
        country: preferences.country,
        fiscal_year_start_month: preferences.fiscal_year_start_month,
        business_type: preferences.business_type,
        expected_version: expectedVersion,
      }),
    },
    options,
  );
}

// ---------------------------------------------------------------------------
// Entity profile — reads/context/get_entity_profile
// ---------------------------------------------------------------------------

export interface EntityProfile {
  entity_id: string;
  display_name: string;
  legal_name: string;
  functional_currency: string;
  accounting_timezone: string;
  profile_kind: string;
  profile_version: string;
  country_pack_version: string;
  primary_book_id: string | null;
  first_posted_at: string | null;
  migration_state: string;
  version: number;
}

export async function getEntityProfile(options: CallOptions = {}): Promise<EntityProfile | null> {
  const row = unwrapV2Read<JsonValue>(
    await financeV2.reads.readContextGetEntityProfile({}, options),
  );
  if (row == null || typeof row !== "object" || Array.isArray(row)) return null;
  const r = row as JsonRecord;
  const s = (v: JsonValue | undefined) => (typeof v === "string" ? v : "");
  const n = (v: JsonValue | undefined) => {
    const x = Number(v);
    return Number.isFinite(x) ? x : 0;
  };
  return {
    entity_id: s(r.entity_id),
    display_name: s(r.display_name),
    legal_name: s(r.legal_name),
    functional_currency: s(r.functional_currency),
    accounting_timezone: s(r.accounting_timezone),
    profile_kind: s(r.profile_kind),
    profile_version: s(r.profile_version),
    country_pack_version: s(r.country_pack_version),
    primary_book_id: typeof r.primary_book_id === "string" ? r.primary_book_id : null,
    first_posted_at: typeof r.first_posted_at === "string" ? r.first_posted_at : null,
    migration_state: s(r.migration_state),
    version: n(r.version),
  };
}

// ---------------------------------------------------------------------------
// Capability scope — GET /api/v2/finance/capabilities (meta read)
// ---------------------------------------------------------------------------

export interface CapabilityScope {
  tenant_id: string;
  organization_id: string;
  entity_id: string;
  membership_id: string;
  role: string;
  book_id: string | null;
  granted_capabilities: string[];
}

/** One operation's availability for the caller, from the capability report. */
export interface OperationAvailability {
  available: boolean;
  /** Why it is unavailable (`vault_not_configured`, `vault_key_invalid`, `missing_capability`, ...). */
  reason: string | null;
}

/** `null` when the report cannot be read or does not list the operation: the
 * caller then lets the server decide rather than blocking the person. */
export async function getOperationAvailability(
  operation: string,
  options: CallOptions = {},
): Promise<OperationAvailability | null> {
  const body = unwrapV2Read<JsonValue>((await financeV2Api.capabilities(options)) as JsonValue);
  if (body == null || typeof body !== "object" || Array.isArray(body)) return null;
  const rows = (body as JsonRecord).operations;
  if (!Array.isArray(rows)) return null;
  for (const row of rows) {
    if (row == null || typeof row !== "object" || Array.isArray(row)) continue;
    const r = row as JsonRecord;
    if (r.operation !== operation) continue;
    return {
      available: r.available === true,
      reason: typeof r.unavailable_reason === "string" ? r.unavailable_reason : null,
    };
  }
  return null;
}

/** The operations the report says this person may not run. An unreadable report
 * denies nothing: the server still decides. */
export async function getDeniedOperations(options: CallOptions = {}): Promise<Set<string>> {
  const body = unwrapV2Read<JsonValue>((await financeV2Api.capabilities(options)) as JsonValue);
  const denied = new Set<string>();
  if (body == null || typeof body !== "object" || Array.isArray(body)) return denied;
  const rows = (body as JsonRecord).operations;
  if (!Array.isArray(rows)) return denied;
  for (const row of rows) {
    if (row == null || typeof row !== "object" || Array.isArray(row)) continue;
    const r = row as JsonRecord;
    if (r.available === false && typeof r.operation === "string") denied.add(r.operation);
  }
  return denied;
}

export async function getCapabilityScope(
  options: CallOptions = {},
): Promise<CapabilityScope | null> {
  const body = (await financeV2Api.capabilities(options)) as JsonValue;
  if (body == null || typeof body !== "object" || Array.isArray(body)) return null;
  const scope = (body as JsonRecord).scope;
  if (scope == null || typeof scope !== "object" || Array.isArray(scope)) return null;
  const r = scope as JsonRecord;
  const s = (v: JsonValue | undefined) => (typeof v === "string" ? v : "");
  return {
    tenant_id: s(r.tenant_id),
    organization_id: s(r.organization_id),
    entity_id: s(r.entity_id),
    membership_id: s(r.membership_id),
    role: s(r.role),
    book_id: typeof r.book_id === "string" ? r.book_id : null,
    granted_capabilities: Array.isArray(r.granted_capabilities)
      ? r.granted_capabilities.filter((v): v is string => typeof v === "string")
      : [],
  };
}
