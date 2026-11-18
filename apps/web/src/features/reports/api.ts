//! Report reads. Statements use the same client as the rest of the app (the
//! plain `start`/`end`/`as_of` reads on the primary book); aging, statements
//! and the control tie-out are spec reads, where the wrapper serialises the
//! `spec` object into the single JSON query parameter the server expects.
//! Money stays the text the server sent.

import {
  financeV2,
  unwrapV2Read,
  type BalanceSheet,
  type CallOptions,
  type IncomeStatement,
  type TrialBalance,
} from "@finops/api-client";

import { accountingApi } from "../../lib/accounting-api";
import { searchParties } from "../suite/api";

export type { BalanceSheet, IncomeStatement, TrialBalance };

/** One page of 200 is the server's largest; more pages follow by cursor. */
export const REPORT_PAGE_LIMIT = 200;

export type ReportSide = "AR" | "AP";

export interface AgingRow {
  open_item_id: string;
  party_id: string;
  document_number: string;
  book_id: string;
  currency: string;
  original_amount: string;
  allocated_as_of: string;
  residual_as_of: string;
  due_date: string;
  days_overdue: number;
  bucket: string;
}

export interface AgingTotals {
  currency: string;
  item_count: number;
  bucket_totals: string[];
  total: string;
}

export interface AgingPage {
  as_of: string;
  bucket_labels: string[];
  rows: AgingRow[];
  totals: AgingTotals[];
  page: { count: number; has_more: boolean; next_cursor: string | null };
}

export interface StatementLine {
  accounting_date: string;
  kind: string;
  source_kind?: string | null;
  amount: string;
  currency: string;
  reference?: string | null;
}

export interface StatementGroup {
  book_id: string;
  currency: string;
  opening_balance: string;
  closing_balance: string;
  line_count: number;
  lines: StatementLine[];
  has_more: boolean;
}

export interface StatementPage {
  party_id: string;
  from: string;
  to: string;
  statements: StatementGroup[];
  page: { has_more: boolean; next_cursor: string | null };
}

export interface TieOutRow {
  side: string;
  currency: string;
  account_id: string;
  account_number: string;
  gl_balance: string;
  subledger_residual: string;
  settlement_held: string;
  expected: string;
  difference: string;
}

export interface TieOutGap {
  side: string | null;
  currency: string | null;
  role: string;
  scope: string;
  reason: string;
}

export interface TieOut {
  as_of: string;
  rows: TieOutRow[];
  gaps: TieOutGap[];
}

export const reportReads = {
  incomeStatement: (range: { start: string; end: string }, options: CallOptions = {}) =>
    accountingApi.incomeStatement({ start: range.start, end: range.end, signal: options.signal }),

  trialBalance: (range: { start: string; end: string }, options: CallOptions = {}) =>
    accountingApi.trialBalance({ start: range.start, end: range.end, signal: options.signal }),

  balanceSheet: (asOf: string, options: CallOptions = {}) =>
    accountingApi.balanceSheet({ as_of: asOf, signal: options.signal }),

  /** Receivables or payables aging as at a date, one cursor page at a time. */
  async aging(
    side: ReportSide,
    params: { asOf: string; cursor: string | null },
    options: CallOptions = {},
  ): Promise<AgingPage> {
    const spec = {
      as_of: params.asOf,
      party_id: null,
      book_id: null,
      currency: null,
      bucket_days: null,
      limit: REPORT_PAGE_LIMIT,
      cursor: params.cursor,
    };
    const read =
      side === "AR" ? financeV2.reads.readReportingArAging : financeV2.reads.readReportingApAging;
    const data = unwrapV2Read<Partial<AgingPage>>(await read({ spec }, options));
    return {
      as_of: data.as_of ?? params.asOf,
      bucket_labels: data.bucket_labels ?? [],
      rows: data.rows ?? [],
      totals: data.totals ?? [],
      page: {
        count: data.page?.count ?? data.rows?.length ?? 0,
        has_more: data.page?.has_more === true,
        next_cursor: data.page?.next_cursor ?? null,
      },
    };
  },

  /** A customer's or vendor's statement for a period, one cursor page at a time. */
  async statement(
    side: ReportSide,
    params: { partyId: string; from: string; to: string; cursor: string | null },
    options: CallOptions = {},
  ): Promise<StatementPage> {
    const spec = {
      party_id: params.partyId,
      from: params.from,
      to: params.to,
      book_id: null,
      currency: null,
      limit: REPORT_PAGE_LIMIT,
      cursor: params.cursor,
    };
    const read =
      side === "AR"
        ? financeV2.reads.readReportingCustomerStatement
        : financeV2.reads.readReportingVendorStatement;
    const data = unwrapV2Read<Partial<StatementPage>>(await read({ spec }, options));
    return {
      party_id: data.party_id ?? params.partyId,
      from: data.from ?? params.from,
      to: data.to ?? params.to,
      statements: data.statements ?? [],
      page: {
        has_more: data.page?.has_more === true,
        next_cursor: data.page?.next_cursor ?? null,
      },
    };
  },

  /** GL against subledger for the receivable and payable control accounts. */
  async tieOut(bookId: string, asOf: string, options: CallOptions = {}): Promise<TieOut> {
    const data = unwrapV2Read<Partial<TieOut>>(
      await financeV2.reads.readReportingControlTieOut(
        { spec: { as_of: asOf, book_id: bookId, currency: null } },
        options,
      ),
    );
    return { as_of: data.as_of ?? asOf, rows: data.rows ?? [], gaps: data.gaps ?? [] };
  },
};

/** Party names by id, so aging rows (which carry only the party id) show a name. */
export async function loadPartyNames(
  role: "CUSTOMER" | "VENDOR",
  options: CallOptions = {},
): Promise<Map<string, string>> {
  const names = new Map<string, string>();
  let cursor: string | undefined;
  for (let pageCount = 0; pageCount < 25; pageCount += 1) {
    const page = await searchParties({ role, status: "ANY", limit: 100, cursor }, options);
    for (const party of page.items) names.set(party.party_id, party.display_name);
    if (!page.next_cursor) break;
    cursor = page.next_cursor;
  }
  return names;
}
