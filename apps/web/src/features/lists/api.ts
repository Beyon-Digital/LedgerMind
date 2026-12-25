//! The standard-layout reads (`.kiro/specs/standard-layout`, API contract
//! B1, B2, B5 to B9). Money arrives as exact text and stays text.

import type { CallOptions, PaymentSuggestion, SortParams } from "@finops/api-client";

import { workspaceKeys } from "../../lib/query";
import type { RuleSuggestion } from "../banking/rules/api";
import { read, readPage, type Page, type PartySummary } from "../suite/api";

// --- B1, B2: banking ---------------------------------------------------------

export interface AccountSummary {
  bank_account_id: string;
  display_name: string;
  currency: string;
  status: string;
  funding_account_id: string | null;
  /** Null for an account outside the books' currency or with no ledger account. */
  book_balance: string | null;
  to_review_count: number;
}

export async function accountSummaries(options: CallOptions = {}): Promise<AccountSummary[]> {
  const page = await read<{ items?: AccountSummary[] }>(
    "banking",
    "account_summaries",
    {},
    options,
  );
  return page?.items ?? [];
}

export interface ReviewLine {
  bank_line_id: string;
  bank_account_id: string;
  bank_account_name: string;
  booking_date: string;
  value_date: string | null;
  /** Positive; `direction` says which way it moved. */
  amount: string;
  direction: "IN" | "OUT";
  currency: string;
  description: string | null;
  reference: string | null;
  payee: string | null;
  row_version: number;
  open_session_id: string | null;
  suggestion: { match_id: string; session_id: string; label: string } | null;
  /** An entry already in the books that no line explains yet. */
  recorded_entry?: {
    journal_id: string;
    journal_number: number;
    accounting_date: string;
    label: string;
  } | null;
  /** The bank rule that would categorise it (`.kiro/specs/bank-rules/`). */
  rule_suggestion?: RuleSuggestion | null;
  /** Exported payments it could be, best first. */
  payment_suggestions?: PaymentSuggestion[];
}

export function reviewQueue(
  params: { bank_account_id?: string; cursor?: string; limit?: number } & SortParams,
  options: CallOptions = {},
): Promise<Page<ReviewLine>> {
  return readPage<ReviewLine>("banking", "review_queue", { ...params }, options);
}

// --- B5: documents with the status a person reads -----------------------------

export type DocumentKindCode = "INVOICE" | "BILL" | "QUOTE" | "CREDIT_NOTE" | "DEBIT_NOTE";

export type DisplayStatus =
  | "DRAFT"
  | "AWAITING_APPROVAL"
  | "AWAITING_PAYMENT"
  | "OVERDUE"
  | "PAID"
  | "VOID"
  | "ISSUED";

export interface DocumentRow {
  header_id: string;
  document_kind: string;
  status: string;
  document_number: string | null;
  temporary_ref: string;
  party_id: string | null;
  party_name: string | null;
  currency: string;
  issue_date: string | null;
  due_date: string | null;
  gross_total: string;
  /** Drafts have zero header totals until issue; this is the lines' sum. */
  lines_gross_total: string;
  memo: string;
  created_at: string;
  row_version: number;
  display_status: DisplayStatus;
  outstanding_amount: string | null;
  bill_id: string | null;
}

export function listWithStatus(
  params: {
    kind: DocumentKindCode;
    bucket?: string;
    party_id?: string;
    q?: string;
    cursor?: string;
    limit?: number;
  } & SortParams,
  options: CallOptions = {},
): Promise<Page<DocumentRow>> {
  return readPage<DocumentRow>("commercial", "list_with_status", { ...params }, options);
}

export interface StatusTotal {
  currency: string;
  bucket: DisplayStatus;
  count: number;
  total: string;
}

export async function statusTotals(
  kind: DocumentKindCode,
  options: CallOptions = {},
): Promise<StatusTotal[]> {
  const page = await read<{ items?: StatusTotal[] }>(
    "commercial",
    "status_totals",
    { kind },
    options,
  );
  return page?.items ?? [];
}

// --- B6: monthly figures -------------------------------------------------------

export interface CashMonth {
  month: string;
  currency: string;
  cash_in: string;
  cash_out: string;
  net: string;
}

export async function cashFlowMonthly(
  months: number,
  options: CallOptions = {},
): Promise<CashMonth[]> {
  const page = await read<{ items?: CashMonth[] }>(
    "reporting",
    "cash_flow_monthly",
    { months },
    options,
  );
  return page?.items ?? [];
}

export interface IncomeMonth {
  month: string;
  currency: string;
  income: string;
  expense: string;
  net_profit: string;
}

export async function incomeStatementMonthly(
  months: number,
  options: CallOptions = {},
): Promise<IncomeMonth[]> {
  const page = await read<{ items?: IncomeMonth[] }>(
    "reporting",
    "income_statement_monthly",
    { months },
    options,
  );
  return page?.items ?? [];
}

// --- B7: payments --------------------------------------------------------------

export interface PaymentListRow {
  payment_id: string;
  direction: string;
  payment_date: string;
  party_id: string | null;
  party_name: string | null;
  amount: string;
  currency: string;
  method: string | null;
  reference: string | null;
  status: "RECORDED" | "REVERSED";
}

export function listPayments(
  params: { direction: "RECEIVED" | "MADE"; q?: string; cursor?: string; limit?: number },
  options: CallOptions = {},
): Promise<Page<PaymentListRow>> {
  return readPage<PaymentListRow>("settlements", "list_payments", params, options);
}

// --- B8: contacts with balances ------------------------------------------------

export interface PartyBalance {
  currency: string;
  receivable: string;
  payable: string;
}

export type PartyWithBalances = PartySummary & { balances?: PartyBalance[] };

export function searchPartiesWithBalances(
  params: { q?: string; status?: string; cursor?: string; limit?: number },
  options: CallOptions = {},
): Promise<Page<PartyWithBalances>> {
  return readPage<PartyWithBalances>("commercial", "search_parties", params, options);
}

// --- B9: record search ---------------------------------------------------------

export type RecordKind = "INVOICE" | "BILL" | "QUOTE" | "CREDIT_NOTE" | "CONTACT" | "ACCOUNT";

export interface RecordHit {
  kind: RecordKind;
  id: string;
  title: string;
  subtitle: string | null;
  amount: string | null;
  currency: string | null;
  status: string | null;
}

export async function searchRecords(q: string, options: CallOptions = {}): Promise<RecordHit[]> {
  const page = await read<{ items?: RecordHit[] }>("core", "search_records", { q }, options);
  return page?.items ?? [];
}

// --- query keys -----------------------------------------------------------------

/** Each list lives under the root that its writes already invalidate. */
export const listKeys = {
  documents: (tenant: string, kind: DocumentKindCode) =>
    kind === "BILL" || kind === "DEBIT_NOTE"
      ? ([...workspaceKeys.tenant(tenant), "money-out", "list", kind] as const)
      : ([...workspaceKeys.moneyIn(tenant), "list", kind] as const),
  payments: (tenant: string, direction: "RECEIVED" | "MADE") =>
    direction === "RECEIVED"
      ? ([...workspaceKeys.moneyIn(tenant), "payments"] as const)
      : ([...workspaceKeys.tenant(tenant), "money-out", "payments"] as const),
  parties: (tenant: string) => [...workspaceKeys.contacts(tenant), "balances"] as const,
  accountSummaries: (tenant: string) => [...workspaceKeys.banking(tenant), "summaries"] as const,
  reviewQueue: (tenant: string) => [...workspaceKeys.banking(tenant), "review"] as const,
  cashFlow: (tenant: string) => [...workspaceKeys.reports(tenant), "cash-flow"] as const,
  income: (tenant: string) => [...workspaceKeys.reports(tenant), "income-monthly"] as const,
  snapshot: (tenant: string, bookId: string | null) =>
    [...workspaceKeys.reports(tenant), "money-snapshot", bookId ?? "none"] as const,
};
