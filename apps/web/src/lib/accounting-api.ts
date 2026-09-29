import {
  activeTenantId,
  registerRequestController,
  releaseRequestController,
  resolveActiveWorkspace,
} from "./active-workspace";
import { readAccessToken } from "./auth";
import { runtimeConfig } from "./runtime-config";

export interface Account {
  id: string;
  account_number: string;
  account_name: string;
  account_type: string;
  balance: string;
  is_active: boolean;
}

export interface LedgerRow {
  id: string;
  journal_entry_id: string;
  posted_at: string;
  description: string;
  debit_amount: string;
  credit_amount: string;
  running_balance: string;
}

export interface GeneralLedger {
  account_number: string;
  account_name: string;
  account_type: string;
  opening_balance: string;
  rows: LedgerRow[];
  closing_balance: string;
}

export interface ReportRow {
  account_number: string;
  account_name: string;
  account_type: string;
  debit_total?: string;
  credit_total?: string;
  net_balance: string;
}

export interface ReportSection {
  name: string;
  rows: ReportRow[];
  total: string;
}

export interface TrialBalance {
  start?: string | null;
  end?: string | null;
  rows: ReportRow[];
  total_debits: string;
  total_credits: string;
  balanced: boolean;
}

export interface IncomeStatement {
  start?: string | null;
  end?: string | null;
  revenue: ReportSection;
  expenses: ReportSection;
  net_income: string;
}

export interface BalanceSheet {
  as_of?: string | null;
  assets: ReportSection;
  liabilities: ReportSection;
  equity: ReportSection;
  liabilities_plus_equity: string;
  balanced: boolean;
}

export interface TenantMapping {
  tenant_id: string;
  label?: string;
  name?: string;
  scopes?: string[];
}

export interface Contact {
  id: string;
  kind: "CUSTOMER" | "VENDOR";
  name: string;
  email?: string | null;
  phone?: string | null;
  notes: string;
  is_active: boolean;
}

export interface ContactSpec {
  kind: "CUSTOMER" | "VENDOR";
  name: string;
  email?: string;
  phone?: string;
  notes?: string;
}

export interface ContactPatch {
  name?: string;
  email?: string;
  phone?: string;
  notes?: string;
  is_active?: boolean;
}

export interface MediaObject {
  id: string;
  bucket: string;
  object_key: string;
  content_type: string;
  size_bytes: number;
  checksum_sha256: string;
  original_filename?: string | null;
  created_at: string;
}

export interface Suggestion {
  id?: string;
  suggestion_type: string;
  payload?: Record<string, unknown>;
  proposed_amount?: string | null;
  status: string;
  created_at?: string | null;
}

export interface TaxCode {
  code: string;
  name?: string;
  rate?: string;
  is_active?: boolean;
}

export interface TaxPackJurisdiction {
  id: string;
  name: string;
  code_count: number;
  codes: string[];
}

export interface TaxPackRole {
  role: string;
  suggested_number: string;
  suggested_name: string;
  account_type: string;
}

export interface TaxPack {
  pack_id: string;
  version: string;
  display_name: string;
  provider?: string | null;
  registration_label: string;
  registration_hint?: string | null;
  notes?: string | null;
  approximate: boolean;
  account_roles: TaxPackRole[];
  jurisdictions: TaxPackJurisdiction[];
}

export interface TaxRegistration {
  id: string;
  pack_id: string;
  pack_version: string;
  jurisdiction: string;
  registration_number: string;
  account_map: Record<string, string>;
  is_active: boolean;
  enabled_at: string;
  disabled_at?: string | null;
  upgraded_from_version?: string | null;
  update_available: boolean;
}

export interface TaxResolveSuggestion {
  registration_id: string;
  pack_id: string;
  code: string;
  name: string;
  jurisdiction: string;
  supply: string;
  reason: string;
  available: boolean;
}

export interface Automation {
  id?: string;
  name: string;
  trigger?: unknown;
  steps?: unknown;
  action?: unknown;
  required_scope?: string | null;
  created_at?: string | null;
}

/** One activity line from GET /api/v1/overview (or the tenant ledger page). */
export interface OverviewActivity {
  id: string;
  journal_entry_id: string;
  posted_at: string;
  description: string;
  account_name: string;
  debit_amount: string;
  credit_amount: string;
}

/** Server-computed dashboard aggregate — Monetary_Strings throughout. */
export interface Overview {
  total_assets: string;
  receivables: string;
  receivable_count: number;
  payables: string;
  payable_count: number;
  net_income: string;
  chart: string[];
  money_in: string;
  money_out: string;
  activity: OverviewActivity[];
}

/** A keyset page of tenant-wide ledger rows joined to their account. */
export interface LedgerPage {
  entries: LedgerPageEntry[];
  next_cursor: string | null;
  total_count: number | null;
}

export type LedgerPageEntry = Omit<LedgerRow, "running_balance"> & {
  account_number: string;
  account_name: string;
};

/** Keyset media page — `next_cursor` is null at the end. */
export interface MediaPage {
  objects: MediaObject[];
  next_cursor?: string | null;
  total_count?: number | null;
}

/** One bounded page of a single account's ledger — newest window first,
 * rows chronological, `next_cursor` resumes toward OLDER history.
 * `opening_balance` already includes all omitted older entries so
 * `running_balance` stays exact across page boundaries. */
export interface AccountLedgerPage {
  account_number: string;
  account_name: string;
  account_type: string;
  opening_balance: string;
  rows: LedgerRow[];
  next_cursor: string | null;
}

/** Aggregate vault stats — no object rows materialized. */
export interface MediaStats {
  total_objects: number;
  total_bytes: number;
  latest_created_at: string | null;
}

/** POST /api/v1/copilot/chat response. */
export interface ChatResponse {
  turn?: { assistant_answer?: string };
  session_id?: string;
  mode?: string;
  model?: string;
  planned_tools?: Array<{ name?: string }>;
}

export interface CopilotTurn {
  turn_index: number;
  user_message: string;
  assistant_answer: string;
  proposed_action?: string | null;
  action_outcome?: string | null;
}

export interface CopilotSession {
  id: string;
  title?: string | null;
  turns: CopilotTurn[];
}

export type ApiErrorKind =
  | "validation" // 400
  | "unauthenticated" // 401
  | "forbidden" // 403
  | "not_found" // 404 — stale/missing entity
  | "conflict" // 409 — optimistic/version/idempotency conflict
  | "throttled" // 429
  | "server" // 5xx
  | "network";

/** Structured REST error — `kind` preserves the status semantics callers
 * must distinguish (e.g. a 409 keeps the draft instead of clearing it). */
export class ApiError extends Error {
  constructor(
    readonly status: number,
    readonly kind: ApiErrorKind,
    message: string,
  ) {
    super(message);
    this.name = "ApiError";
  }
}

export function errorKind(status: number): ApiErrorKind {
  switch (status) {
    case 400:
      return "validation";
    case 401:
      return "unauthenticated";
    case 403:
      return "forbidden";
    case 404:
      return "not_found";
    case 409:
      return "conflict";
    case 429:
      return "throttled";
    default:
      return status >= 500 ? "server" : "network";
  }
}

export interface CallOptions {
  /** Query-manager cancellation signal — forwarded to fetch. The internal
   * workspace-abort controller always applies in addition. */
  signal?: AbortSignal;
}

interface WiredRequest {
  init: RequestInit;
  controller: AbortController;
  url: string;
}

/** Auth + `x-tenant-id` headers and the two abort sources (workspace-switch
 * registry + caller signal) wired into one controller. `release()` must be
 * called once the body is consumed — the registration is what lets a
 * workspace switch abort the in-flight read. */
function wireRequest(
  path: string,
  init: RequestInit,
  options: CallOptions,
): WiredRequest & { release: () => void } {
  const token = readAccessToken();
  const headers = new Headers(init.headers);
  if (init.body) headers.set("content-type", "application/json");
  if (token) headers.set("authorization", `Bearer ${token}`);
  // Every tenant-scoped call carries the EXPLICITLY active workspace id —
  // never a first-membership accident. Headers are set at send time, so a
  // request fired before workspace resolution omits it (the server then
  // applies its canonical default) — it is never sent to the WRONG tenant.
  const tenantId = activeTenantId();
  if (tenantId) headers.set("x-tenant-id", tenantId);
  const controller = new AbortController();
  // Two abort sources funnel into one controller: the workspace-switch
  // registry (below) AND the caller's signal (TanStack Query cancellation).
  if (options.signal) {
    if (options.signal.aborted) controller.abort(options.signal.reason);
    else
      options.signal.addEventListener("abort", () => controller.abort(options.signal?.reason), {
        once: true,
      });
  }
  registerRequestController(controller);
  return {
    init: { ...init, headers, signal: controller.signal },
    controller,
    url: `${runtimeConfig().apiBaseUrl}${path}`,
    release: () => releaseRequestController(controller),
  };
}

async function readErrorDetail(response: Response): Promise<string> {
  try {
    const body = (await response.json()) as {
      error?: { message?: unknown } | string;
    };
    if (typeof body?.error === "string") return body.error;
    if (typeof body?.error?.message === "string") return body.error.message;
  } catch {
    // non-JSON error body — fall through to the status-only message
  }
  return "";
}

/** Transport failures (DNS, refused, reset) surface as ApiError 'network' —
 * callers can distinguish them from HTTP errors; aborts pass through so
 * query cancellation still works. */
function networkOrRethrow(e: unknown): never {
  if (e instanceof DOMException && e.name === "AbortError") throw e;
  if (e instanceof ApiError) throw e;
  throw new ApiError(0, "network", e instanceof Error ? e.message : "Network request failed");
}

async function throwApiError(response: Response): Promise<never> {
  const detail = await readErrorDetail(response);
  throw new ApiError(
    response.status,
    errorKind(response.status),
    detail ? `${detail} (${response.status})` : `Could not load live data (${response.status}).`,
  );
}

async function request<T>(
  path: string,
  init: RequestInit = {},
  options: CallOptions = {},
): Promise<T> {
  return requestJson(path, init, options);
}

/** The tenant-scoped JSON request used by every typed client — also exported
 * for sibling clients (copilot-api) so auth/tenant/abort wiring has ONE home. */
export async function requestJson<T>(
  path: string,
  init: RequestInit = {},
  options: CallOptions = {},
): Promise<T> {
  const wired = wireRequest(path, init, options);
  // The controller stays registered until the BODY is consumed — a workspace
  // switch during decode must still abort, or the stale payload (e.g. a
  // copilot session id) could land on the new workspace.
  try {
    const response = await fetch(wired.url, wired.init).catch(networkOrRethrow);
    if (!response.ok) await throwApiError(response);
    return (await response.json()) as T;
  } finally {
    wired.release();
  }
}

export interface StreamedResponse {
  response: Response;
  /** Unregister the workspace-abort source — call when the stream closes. */
  release: () => void;
}

/** `request` for streaming endpoints (SSE): returns the raw Response once
 * headers pass, keeping the workspace-abort registration alive until the
 * caller releases it. `allowStatuses` statuses return normally (their body
 * still needs parsing — e.g. a 409 carrying a payload). */
export async function apiFetch(
  path: string,
  init: RequestInit = {},
  options: CallOptions & { allowStatuses?: number[] } = {},
): Promise<StreamedResponse> {
  const wired = wireRequest(path, init, options);
  try {
    const response = await fetch(wired.url, wired.init).catch(networkOrRethrow);
    if (!response.ok && !(options.allowStatuses ?? []).includes(response.status)) {
      await throwApiError(response);
    }
    return { response, release: wired.release };
  } catch (e) {
    wired.release();
    throw e;
  }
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
  tenants: async (options: CallOptions = {}) => {
    const payload = await request<{
      tenant_mappings: TenantMapping[];
      active_tenant_context?: string;
    }>("/auth/tenants", {}, options);
    // resolveActiveWorkspace MUST run here — it persists the choice and
    // sets the tenant for subsequent requests. The returned `workspace` is a
    // fetch-time snapshot: live label/id belong to `activeWorkspace()` —
    // do not render the snapshot across workspace switches.
    const workspace = resolveActiveWorkspace(payload);
    return { ...payload, workspace };
  },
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
  uploadMedia: async (file: File): Promise<MediaObject> => {
    const token = readAccessToken();
    const tenantId = activeTenantId();
    const response = await fetch(`${runtimeConfig().apiBaseUrl}/api/v1/media`, {
      method: "POST",
      headers: {
        ...(token ? { authorization: `Bearer ${token}` } : {}),
        ...(tenantId ? { "x-tenant-id": tenantId } : {}),
        "content-type": file.type || "application/octet-stream",
        "x-filename": file.name,
      },
      body: file,
    });
    if (!response.ok) throw new Error(`Upload failed (${response.status}).`);
    const body = (await response.json()) as { object?: MediaObject };
    if (!body.object) throw new Error("Upload returned no object.");
    return body.object;
  },
  downloadMedia: async (id: string): Promise<{ blob: Blob; name: string }> => {
    const token = readAccessToken();
    const tenantId = activeTenantId();
    const response = await fetch(
      `${runtimeConfig().apiBaseUrl}/api/v1/media/${encodeURIComponent(id)}/download`,
      {
        headers: {
          ...(token ? { authorization: `Bearer ${token}` } : {}),
          ...(tenantId ? { "x-tenant-id": tenantId } : {}),
        },
      },
    );
    if (!response.ok) throw new Error(`Download failed (${response.status}).`);
    const disposition = response.headers.get("content-disposition") ?? "";
    const match = /filename="?([^";]+)"?/.exec(disposition);
    return { blob: await response.blob(), name: match?.[1] ?? "download" };
  },
  suggestions: (options: CallOptions = {}) =>
    request<Suggestion[]>("/api/v1/copilot/suggestions", {}, options),
  automations: (options: CallOptions = {}) =>
    request<Automation[]>("/api/v1/copilot/automations", {}, options),
};

/** Parse a Monetary_String into a fixed-point bigint (scale 4) without float drift. */
export function scaledMoney(value: string | undefined | null): bigint {
  const trimmed = (value ?? "").trim();
  if (!/^-?\d+(\.\d+)?$/.test(trimmed)) return 0n;
  const negative = trimmed.startsWith("-");
  const [whole = "0", frac = ""] = trimmed.replace("-", "").split(".");
  const scaled = BigInt(whole) * 10000n + BigInt((frac + "0000").slice(0, 4));
  return negative ? -scaled : scaled;
}

/** Render a scale-4 bigint as a grouped Monetary_String. */
export function formatScaled(total: bigint): string {
  const negative = total < 0n;
  const abs = negative ? -total : total;
  const whole = abs / 10000n;
  const frac = String(abs % 10000n).padStart(4, "0");
  const grouped = whole.toString().replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `${negative ? "-" : ""}${grouped}.${frac}`;
}

/** Sum string-encoded Monetary_Strings without binary float drift. */
export function sumMoney(values: Array<string | undefined | null>): string {
  let total = 0n;
  for (const value of values) total += scaledMoney(value);
  return formatScaled(total);
}
