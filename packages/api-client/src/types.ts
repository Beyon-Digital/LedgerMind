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
  /** The person's role in the workspace, e.g. `COMPANY_OWNER`. */
  role?: string;
  /** The workspace's state. Suspended workspaces are not listed. */
  status?: string;
  /** The accounting firm this membership comes from, when the person is on
   * the workspace as one of a firm's people. */
  firm?: { id: string; name: string } | null;
}

export interface Contact {
  id: string;
  kind: "CUSTOMER" | "VENDOR";
  name: string;
  email?: string | null;
  phone?: string | null;
  notes: string;
  is_active: boolean;
  /** Canonical `parties.party_id` — null while a pre-cutover contact is
   * unmapped (listed but read-only until `commercial.contacts.import`
   * claims it). */
  party_id: string | null;
  /** `parties.row_version` — the optimistic-concurrency gate for
   * `commercial.party.update` (null when unmapped). */
  row_version: number | null;
}

export interface ContactSpec {
  kind: "CUSTOMER" | "VENDOR";
  name: string;
  email?: string;
  phone?: string;
  notes?: string;
  /** Create even though similar parties exist (the person was shown them). */
  acknowledgeDuplicates?: boolean;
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

/** One activity line from `reads/reporting/overview`. */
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

/** Keyset media page — `next_cursor` is null at the end. */
export interface MediaPage {
  objects: MediaObject[];
  next_cursor?: string | null;
  total_count?: number | null;
}

/** Aggregate vault stats — no object rows materialized. */
export interface MediaStats {
  total_objects: number;
  total_bytes: number;
  latest_created_at: string | null;
}

/** `POST /api/v1/copilot/chat` response. */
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
