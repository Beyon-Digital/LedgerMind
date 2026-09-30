import { requestJson } from "./http";
import { downloadRaw, rawUpload } from "./upload";
import type { CallOptions } from "./http";
import type {
  Account,
  AccountLedgerPage,
  Automation,
  BalanceSheet,
  ChatResponse,
  Contact,
  ContactPatch,
  ContactSpec,
  CopilotSession,
  GeneralLedger,
  IncomeStatement,
  LedgerPage,
  MediaObject,
  MediaPage,
  MediaStats,
  Overview,
  Suggestion,
  TaxCode,
  TaxPack,
  TaxRegistration,
  TaxResolveSuggestion,
  TenantMapping,
  TrialBalance,
} from "./types";

function request<T>(path: string, init: RequestInit = {}, options: CallOptions = {}): Promise<T> {
  return requestJson<T>(path, init, options);
}

/** Result of `tenants()` — the workspace resolver lives in the app layer
 * (localStorage on web, AsyncStorage on mobile), so the raw payload comes
 * back untouched for the caller to resolve + persist. */
export interface TenantsPayload {
  tenant_mappings: TenantMapping[];
  active_tenant_context?: string;
}


export const accountingApi = {
  accounts: (options: CallOptions = {}) =>
    request<{ accounts: Account[] }>("/api/v1/accounts", {}, options),
  account: (number: string, options: CallOptions = {}) =>
    request<{ account: Account }>(`/api/v1/accounts/${encodeURIComponent(number)}`, {}, options),
  ledger: (number: string, options: CallOptions = {}) =>
    request<GeneralLedger>(`/api/v1/ledger/${encodeURIComponent(number)}`, {}, options),
  /** Per-account keyset page — newest window first, `cursor` resumes toward
   * older history. Every page stays reachable (no ASC+LIMIT truncation). */
  accountLedgerPage: (
    number: string,
    params: { cursor?: string; limit?: number } & CallOptions = {},
  ) => {
    const query = new URLSearchParams();
    if (params.cursor) query.set("cursor", params.cursor);
    if (params.limit) query.set("limit", String(params.limit));
    const suffix = query.size ? `?${query.toString()}` : "";
    return request<AccountLedgerPage>(
      `/api/v1/ledger/${encodeURIComponent(number)}/page${suffix}`,
      {},
      { signal: params.signal },
    );
  },
  trialBalance: (options: CallOptions = {}) =>
    request<TrialBalance>("/api/v1/reports/trial-balance", {}, options),
  incomeStatement: (options: CallOptions = {}) =>
    request<IncomeStatement>("/api/v1/reports/income-statement", {}, options),
  balanceSheet: (options: CallOptions = {}) =>
    request<BalanceSheet>("/api/v1/reports/balance-sheet", {}, options),
  tenants: (options: CallOptions = {}) =>
    request<TenantsPayload>("/auth/tenants", {}, options),
  /** Server-computed dashboard aggregate — one request, no per-account fan-out. */
  overview: (options: CallOptions = {}) => request<Overview>("/api/v1/overview", {}, options),
  /** Tenant-wide keyset ledger page — newest first, `cursor` resumes. */
  ledgerPage: (
    params: { cursor?: string; limit?: number; includeCount?: boolean } & CallOptions = {},
  ) => {
    const query = new URLSearchParams();
    if (params.cursor) query.set("cursor", params.cursor);
    if (params.limit) query.set("limit", String(params.limit));
    if (params.includeCount) query.set("include_count", "true");
    const suffix = query.size ? `?${query.toString()}` : "";
    return request<LedgerPage>(`/api/v1/ledger${suffix}`, {}, { signal: params.signal });
  },
  /** Bounded pending copilot suggestions — fails loudly, never an empty-list lie. */
  pendingSuggestions: (limit = 50, options: CallOptions = {}) =>
    request<Suggestion[]>(`/api/v1/copilot/suggestions/pending?limit=${limit}`, {}, options),
  chat: (body: { message: string; session_id?: string; mode?: string; model?: string }) =>
    request<ChatResponse>("/api/v1/copilot/chat", {
      method: "POST",
      body: JSON.stringify(body),
    }),
  /** Aggregate media stats — one statement, no row materialization. */
  mediaStats: (options: CallOptions = {}) =>
    request<MediaStats>("/api/v1/media/stats", {}, options),
  /** One keyset page of vault objects (created_at,id DESC) — `cursor`
   * resumes; no OFFSET and no client-side walk, so paging stays bounded
   * and cannot drift under concurrent uploads. */
  mediaPage: (
    params: { cursor?: string; limit?: number; includeCount?: boolean } & CallOptions = {},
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
  downloadMedia: (id: string): Promise<{ bytes: ArrayBuffer; name: string }> =>
    downloadRaw(id),
  /** Raw-body media upload — Blob on web; native file-URI uploads go
   * through the app layer (expo-file-system uploadAsync). */
  uploadMedia: (input: { name: string; contentType: string; body: Blob }) => rawUpload(input),
  taxCodes: (options: CallOptions = {}) =>
    request<{ tax_codes: TaxCode[] }>("/api/v1/tax/codes", {}, options),
  taxPacks: (options: CallOptions = {}) =>
    request<{ packs: TaxPack[] }>("/api/v1/tax/packs", {}, options),
  taxRegistrations: (options: CallOptions = {}) =>
    request<{ registrations: TaxRegistration[] }>(
      "/api/v1/tax/registrations?include_inactive=true",
      {},
      options,
    ),
  enableTaxPack: (spec: {
    pack_id: string;
    jurisdiction: string;
    registration_number?: string;
    account_map?: Record<string, string>;
  }) =>
    request<{ registration: TaxRegistration }>("/api/v1/tax/registrations", {
      method: "POST",
      body: JSON.stringify(spec),
    }),
  disableTaxRegistration: (id: string) =>
    request<{ registration: TaxRegistration }>(
      `/api/v1/tax/registrations/${encodeURIComponent(id)}`,
      { method: "DELETE" },
    ),
  upgradeTaxRegistration: (id: string) =>
    request<{ registration: TaxRegistration }>(
      `/api/v1/tax/registrations/${encodeURIComponent(id)}/upgrade`,
      { method: "POST" },
    ),
  resolveTax: (params: {
    registration_id?: string;
    jurisdiction?: string;
    counterparty_country?: string;
    counterparty_region?: string;
    home_region?: string;
    document_date?: string;
    direction?: string;
  }) => {
    const query = new URLSearchParams();
    for (const [key, value] of Object.entries(params)) {
      if (value) query.set(key, value);
    }
    const suffix = query.size > 0 ? `?${query.toString()}` : "";
    return request<{ suggestions: TaxResolveSuggestion[] }>(`/api/v1/tax/resolve${suffix}`);
  },
  contacts: (params: { kind?: string } & CallOptions = {}) => {
    const query = new URLSearchParams();
    if (params.kind) query.set("kind", params.kind);
    const suffix = query.size ? `?${query.toString()}` : "";
    return request<{ contacts: Contact[] }>(
      `/api/v1/contacts${suffix}`,
      {},
      { signal: params.signal },
    );
  },
  createContact: (spec: ContactSpec) =>
    request<{ contact: Contact }>("/api/v1/contacts", {
      method: "POST",
      body: JSON.stringify(spec),
    }),
  updateContact: (id: string, patch: ContactPatch) =>
    request<{ contact: Contact }>(`/api/v1/contacts/${encodeURIComponent(id)}`, {
      method: "PATCH",
      body: JSON.stringify(patch),
    }),
  deactivateContact: (id: string) =>
    request<{ contact: Contact }>(`/api/v1/contacts/${encodeURIComponent(id)}`, {
      method: "DELETE",
    }),
  /** Owner-scoped persisted thread — the same session id `chat` echoes. */
  copilotSession: (id: string, options: CallOptions = {}) =>
    request<CopilotSession>(`/api/v1/copilot/sessions/${encodeURIComponent(id)}`, {}, options),
  upsertAccount: (spec: { account_number: string; account_name: string; account_type: string }) =>
    request<unknown>("/api/v1/accounts", { method: "POST", body: JSON.stringify(spec) }),
  postJournalEntry: (spec: {
    description: string;
    value_date: string;
    lines: Array<{ account_number: string; debit_amount?: string; credit_amount?: string }>;
  }) =>
    request<unknown>("/api/v1/journal-entries", {
      method: "POST",
      body: JSON.stringify(spec),
    }),
  suggestions: (options: CallOptions = {}) =>
    request<Suggestion[]>("/api/v1/copilot/suggestions", {}, options),
  automations: (options: CallOptions = {}) =>
    request<Automation[]>("/api/v1/copilot/automations", {}, options),
};
