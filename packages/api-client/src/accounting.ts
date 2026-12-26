import { requestJson } from "./http";
import { downloadRaw, rawUpload } from "./upload";
import type { CallOptions } from "./http";
import { keyedByContent } from "./idempotency";
import { financeV2Api, unwrapV2Read } from "./finance-v2";
import type { JsonRecord, JsonValue } from "./finance-v2.generated";
import type {
  BalanceSheet,
  ChatResponse,
  Contact,
  ContactPatch,
  ContactSpec,
  CopilotSession,
  IncomeStatement,
  MediaPage,
  MediaObject,
  MediaStats,
  Overview,
  Suggestion,
  TenantMapping,
  TrialBalance,
} from "./types";

function request<T>(path: string, init: RequestInit = {}, options: CallOptions = {}): Promise<T> {
  return requestJson<T>(path, init, options);
}

function q(params: Record<string, string | number | boolean | undefined | null>): string {
  const p = new URLSearchParams();
  for (const [key, value] of Object.entries(params)) {
    if (value !== undefined && value !== null && value !== "") p.set(key, String(value));
  }
  const s = p.toString();
  return s ? `?${s}` : "";
}

const READS = "/api/v2/finance/reads";

/** Result of `tenants()` — the workspace resolver lives in the app layer
 * (localStorage on web, AsyncStorage on mobile), so the raw payload comes
 * back untouched for the caller to resolve + persist. */
export interface TenantsPayload {
  tenant_mappings: TenantMapping[];
  active_tenant_context?: string;
}

/** One page of canonical contacts (parties + unmapped legacy rows). */
interface ContactPage {
  items: Contact[];
  next_cursor: string | null;
}

/** Throw the truthful error for a pre-cutover contact that was never claimed
 * into the canonical `parties` model — it can be listed but not edited or
 * deactivated until `commercial.contacts.import` maps it. */
function requireMappedContact(contact: Contact): asserts contact is Contact & {
  party_id: string;
  row_version: number;
} {
  if (contact.party_id == null || contact.row_version == null) {
    throw new Error(
      `${contact.name} predates the canonical model and is not migrated yet — run commercial.contacts.import first.`,
    );
  }
}

function partyChannels(patch: ContactPatch): JsonRecord[] {
  const channels: JsonRecord[] = [];
  if (patch.email != null && patch.email !== "") {
    channels.push({
      channel_key: "email",
      channel: "EMAIL",
      channel_value: patch.email,
      is_primary: true,
    });
  }
  if (patch.phone != null && patch.phone !== "") {
    channels.push({
      channel_key: "phone",
      channel: "PHONE",
      channel_value: patch.phone,
      is_primary: true,
    });
  }
  return channels;
}

export const accountingApi = {
  trialBalance: async (
    params: { start?: string; end?: string } & CallOptions = {},
  ): Promise<TrialBalance> =>
    unwrapV2Read<TrialBalance>(
      await request<JsonValue>(
        `${READS}/reporting/trial_balance${q({ start: params.start, end: params.end })}`,
        {},
        { signal: params.signal },
      ),
    ),
  incomeStatement: async (
    params: { start?: string; end?: string } & CallOptions = {},
  ): Promise<IncomeStatement> =>
    unwrapV2Read<IncomeStatement>(
      await request<JsonValue>(
        `${READS}/reporting/income_statement${q({ start: params.start, end: params.end })}`,
        {},
        { signal: params.signal },
      ),
    ),
  balanceSheet: async (params: { as_of?: string } & CallOptions = {}): Promise<BalanceSheet> =>
    unwrapV2Read<BalanceSheet>(
      await request<JsonValue>(
        `${READS}/reporting/balance_sheet${q({ as_of: params.as_of })}`,
        {},
        { signal: params.signal },
      ),
    ),
  tenants: (options: CallOptions = {}) => request<TenantsPayload>("/auth/tenants", {}, options),
  /** Server-computed dashboard aggregate — one request, no per-account fan-out. */
  overview: async (options: CallOptions = {}): Promise<Overview> =>
    unwrapV2Read<Overview>(await request<JsonValue>(`${READS}/reporting/overview`, {}, options)),
  /** Bounded pending copilot suggestions — fails loudly, never an empty-list lie. */
  pendingSuggestions: (limit = 50, options: CallOptions = {}) =>
    request<Suggestion[]>(`/api/v1/copilot/suggestions/pending?limit=${limit}`, {}, options),
  chat: (body: { message: string; session_id?: string; mode?: string; model?: string }) =>
    request<ChatResponse>("/api/v1/copilot/chat", {
      method: "POST",
      body: JSON.stringify(body),
    }),
  /** One stored file, for the name a person knows it by. */
  media: (id: string, options: CallOptions = {}) =>
    request<MediaObject>(`/api/v1/media/${encodeURIComponent(id)}`, {}, options),
  /** Aggregate media stats — one statement, no row materialization. */
  mediaStats: (options: CallOptions = {}) =>
    request<MediaStats>("/api/v1/media/stats", {}, options),
  /** One keyset page of vault objects (created_at,id DESC) — `cursor`
   * resumes; no OFFSET and no client-side walk, so paging stays bounded
   * and cannot drift under concurrent uploads. */
  mediaPage: (
    params: {
      cursor?: string;
      limit?: number;
      includeCount?: boolean;
    } & CallOptions = {},
  ) => {
    const query = new URLSearchParams();
    if (params.cursor) query.set("cursor", params.cursor);
    if (params.limit) query.set("limit", String(params.limit));
    if (params.includeCount) query.set("include_count", "true");
    const suffix = query.size ? `?${query.toString()}` : "";
    return request<MediaPage>(`/api/v1/media${suffix}`, {}, { signal: params.signal });
  },
  /** Raw bytes of a media object — the app layer decides persistence
   * (Blob download on web, file write + share sheet on mobile). */
  downloadMedia: (id: string): Promise<{ bytes: ArrayBuffer; name: string }> => downloadRaw(id),
  /** Raw-body media upload — Blob on web; native file-URI uploads go
   * through the app layer (expo-file-system uploadAsync). */
  uploadMedia: (input: { name: string; contentType: string; body: Blob }) => rawUpload(input),
  /** Customers/vendors — canonical `reads/commercial/list_contacts` folded
   * over bounded keyset pages (same 40-page cap as listBookAccounts). The list
   * is read-only: it never runs `commercial.contacts.import` (a write on every
   * load). Claiming old `contacts` rows is an explicit command for old
   * workspaces, and the list no longer reads that table. */
  contacts: async (params: { kind?: string } & CallOptions = {}) => {
    const contacts: Contact[] = [];
    let cursor: string | undefined;
    for (let page = 0; page < 40; page++) {
      const env = unwrapV2Read<ContactPage>(
        await request<JsonValue>(
          `${READS}/commercial/list_contacts${q({ kind: params.kind, cursor, limit: 200 })}`,
          {},
          { signal: params.signal },
        ),
      );
      contacts.push(...env.items);
      if (!env.next_cursor) break;
      cursor = env.next_cursor;
    }
    return { contacts };
  },
  /** `commercial.party.create` — role derives from the v1 `kind`; email and
   * phone become canonical contact channels (UPPERCASE wire enums). `key` is
   * the form's own: two contacts can be entered alike, and a key made from what
   * was typed would drop the second. */
  createContact: (spec: ContactSpec, key: string) => {
    const payload: JsonRecord = {
      display_name: spec.name,
      party_kind: "ORGANIZATION",
      notes: spec.notes ?? "",
      roles: [spec.kind],
      addresses: [],
      channels: partyChannels(spec),
      tax_identities: [],
    };
    if (spec.acknowledgeDuplicates) payload.acknowledge_duplicates = true;
    return financeV2Api.commandWithRecovery(
      "commercial.party.create",
      payload,
      key,
    );
  },
  /** `commercial.party.update` — optimistic-concurrency gate rides the
   * party's `row_version` from the list read. Email/phone upsert by
   * `channel_key` (canonical channels cannot be cleared through update —
   * clearing is a limitation of the canonical op). */
  updateContact: (contact: Contact, patch: ContactPatch, key?: string) => {
    requireMappedContact(contact);
    const payload: JsonRecord = {
      party_id: contact.party_id,
      expected_version: contact.row_version,
      open_roles: [],
      close_roles: [],
      addresses: [],
      channels: partyChannels(patch),
      tax_identities: [],
    };
    if (patch.name != null) payload.display_name = patch.name;
    if (patch.notes != null) payload.notes = patch.notes;
    if (patch.is_active != null) payload.status = patch.is_active ? "ACTIVE" : "INACTIVE";
    return financeV2Api.commandWithRecovery(
      "commercial.party.update",
      payload,
      key ??
        keyedByContent(
          "commercial.party.update",
          payload,
          "The payload holds the version being replaced, so the same change can only apply once.",
        ),
    );
  },
  /** Canonical deactivate — `party.update` with `status:"INACTIVE"`. */
  deactivateContact: (contact: Contact, key?: string) => {
    requireMappedContact(contact);
    const payload: JsonRecord = {
      party_id: contact.party_id,
      expected_version: contact.row_version,
      status: "INACTIVE",
      open_roles: [],
      close_roles: [],
      addresses: [],
      channels: [],
      tax_identities: [],
    };
    return financeV2Api.commandWithRecovery(
      "commercial.party.update",
      payload,
      key ??
        keyedByContent(
          "commercial.party.deactivate",
          payload,
          "The payload holds the version being replaced, so the same change can only apply once.",
        ),
    );
  },
  /** Owner-scoped persisted thread — the same session id `chat` echoes. */
  copilotSession: (id: string, options: CallOptions = {}) =>
    request<CopilotSession>(`/api/v1/copilot/sessions/${encodeURIComponent(id)}`, {}, options),
  /** Chart-of-accounts write — canonical `core.accounts.upsert` (the proven
   * modal path). `key` is the form's own: a key made from the content alone
   * replays the first save when an account is changed back to what it was. */
  upsertAccount: (
    spec: {
      account_number: string;
      account_name: string;
      account_type: string;
      is_active?: boolean;
    },
    key: string,
  ) => {
    const payload: JsonRecord = {
      account_number: spec.account_number,
      account_name: spec.account_name,
      account_type: spec.account_type,
      is_active: spec.is_active ?? true,
    };
    return financeV2Api.commandWithRecovery(
      "core.accounts.upsert",
      payload,
      key,
    );
  },
};
