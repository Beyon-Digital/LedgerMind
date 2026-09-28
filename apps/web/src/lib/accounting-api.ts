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

async function request<T>(path: string, init: RequestInit = {}): Promise<T> {
  const token = readAccessToken();
  const headers = new Headers(init.headers);
  if (init.body) headers.set("content-type", "application/json");
  if (token) headers.set("authorization", `Bearer ${token}`);
  const response = await fetch(`${runtimeConfig().apiBaseUrl}${path}`, { ...init, headers });
  if (!response.ok) {
    let detail = "";
    try {
      const body = (await response.json()) as {
        error?: { message?: unknown } | string;
      };
      if (typeof body?.error === "string") detail = body.error;
      else if (typeof body?.error?.message === "string") detail = body.error.message;
    } catch {
      // non-JSON error body — fall through to the status-only message
    }
    throw new Error(
      detail ? `${detail} (${response.status})` : `Could not load live data (${response.status}).`,
    );
  }
  return response.json() as Promise<T>;
}

export const accountingApi = {
  accounts: () => request<{ accounts: Account[] }>("/api/v1/accounts"),
  account: (number: string) =>
    request<{ account: Account }>(`/api/v1/accounts/${encodeURIComponent(number)}`),
  ledger: (number: string) =>
    request<GeneralLedger>(`/api/v1/ledger/${encodeURIComponent(number)}`),
  trialBalance: () => request<TrialBalance>("/api/v1/reports/trial-balance"),
  incomeStatement: () => request<IncomeStatement>("/api/v1/reports/income-statement"),
  balanceSheet: () => request<BalanceSheet>("/api/v1/reports/balance-sheet"),
  tenants: () =>
    request<{ tenant_mappings: TenantMapping[]; active_tenant_context?: string }>("/auth/tenants"),
  media: async () => {
    // The service caps a page at 200 objects — walk pages until a short one.
    const limit = 200;
    const objects: MediaObject[] = [];
    for (let offset = 0; offset < limit * 50; offset += limit) {
      const page = await request<{ objects: MediaObject[] }>(
        `/api/v1/media?limit=${limit}&offset=${offset}`,
      );
      objects.push(...page.objects);
      if (page.objects.length < limit) break;
    }
    return { objects };
  },
  taxCodes: () => request<{ tax_codes: TaxCode[] }>("/api/v1/tax/codes"),
  taxPacks: () => request<{ packs: TaxPack[] }>("/api/v1/tax/packs"),
  taxRegistrations: () =>
    request<{ registrations: TaxRegistration[] }>(
      "/api/v1/tax/registrations?include_inactive=true",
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
    const response = await fetch(`${runtimeConfig().apiBaseUrl}/api/v1/media`, {
      method: "POST",
      headers: {
        ...(token ? { authorization: `Bearer ${token}` } : {}),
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
    const response = await fetch(
      `${runtimeConfig().apiBaseUrl}/api/v1/media/${encodeURIComponent(id)}/download`,
      { headers: token ? { authorization: `Bearer ${token}` } : {} },
    );
    if (!response.ok) throw new Error(`Download failed (${response.status}).`);
    const disposition = response.headers.get("content-disposition") ?? "";
    const match = /filename="?([^";]+)"?/.exec(disposition);
    return { blob: await response.blob(), name: match?.[1] ?? "download" };
  },
  suggestions: () => request<Suggestion[]>("/api/v1/copilot/suggestions"),
  automations: () => request<Automation[]>("/api/v1/copilot/automations"),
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
