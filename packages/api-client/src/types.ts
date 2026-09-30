/** Wire shapes mirrored from apps/core — Monetary_Strings (scale-4 decimals)
 * stay strings end to end; never parse into binary floats. */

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
