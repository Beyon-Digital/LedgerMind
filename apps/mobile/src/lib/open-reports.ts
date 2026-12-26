//! Who owes and who is owed, by age, and one customer's or vendor's statement:
//! the web's `reports/api` reads. Totals are the server's; amounts in different
//! currencies are never added together.

import { financeV2, unwrapV2Read, type CallOptions } from "@finops/api-client";

/** AR: what customers owe. AP: what is owed to vendors. */
export type ReportSide = "AR" | "AP";

export interface AgingRow {
  open_item_id: string;
  party_id: string;
  document_number: string;
  currency: string;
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

export interface Aging {
  bucket_labels: string[];
  rows: AgingRow[];
  totals: AgingTotals[];
  next_cursor: string | null;
}

export interface StatementLine {
  accounting_date: string;
  kind: string;
  amount: string;
  currency: string;
  reference?: string | null;
}

export interface StatementGroup {
  book_id: string;
  currency: string;
  opening_balance: string;
  closing_balance: string;
  lines: StatementLine[];
}

const LIMIT = 200;

export async function getAging(
  side: ReportSide,
  params: { asOf: string; cursor?: string | null },
  options: CallOptions = {},
): Promise<Aging> {
  const read =
    side === "AR"
      ? financeV2.reads.readReportingArAging
      : financeV2.reads.readReportingApAging;
  const data = unwrapV2Read<
    Partial<Omit<Aging, "next_cursor">> & {
      page?: { next_cursor?: string | null };
    }
  >(
    await read(
      {
        spec: {
          as_of: params.asOf,
          party_id: null,
          book_id: null,
          currency: null,
          bucket_days: null,
          limit: LIMIT,
          cursor: params.cursor ?? null,
        } as never,
      },
      options,
    ),
  );
  return {
    bucket_labels: data.bucket_labels ?? [],
    rows: data.rows ?? [],
    totals: data.totals ?? [],
    next_cursor: data.page?.next_cursor ?? null,
  };
}

export async function getStatement(
  side: ReportSide,
  params: { partyId: string; from: string; to: string },
  options: CallOptions = {},
): Promise<{ groups: StatementGroup[]; more: boolean }> {
  const read =
    side === "AR"
      ? financeV2.reads.readReportingCustomerStatement
      : financeV2.reads.readReportingVendorStatement;
  const data = unwrapV2Read<{
    statements?: StatementGroup[];
    page?: { has_more?: boolean };
  }>(
    await read(
      {
        spec: {
          party_id: params.partyId,
          from: params.from,
          to: params.to,
          book_id: null,
          currency: null,
          limit: LIMIT,
          cursor: null,
        } as never,
      },
      options,
    ),
  );
  return {
    groups: data.statements ?? [],
    more: data.page?.has_more === true,
  };
}

/** One control account, in one currency, against the documents behind it. */
export interface TieOutRow {
  side: string;
  currency: string;
  account_id: string;
  account_number: string;
  gl_balance: string;
  subledger_residual: string;
  settlement_held: string;
  difference: string;
}

/** Something the check could not cover, named by the server's own codes. */
export interface TieOutGap {
  role: string;
  reason: string;
}

export async function getTieOut(
  bookId: string,
  asOf: string,
  options: CallOptions = {},
): Promise<{ rows: TieOutRow[]; gaps: TieOutGap[] }> {
  const data = unwrapV2Read<{ rows?: TieOutRow[]; gaps?: TieOutGap[] }>(
    await financeV2.reads.readReportingControlTieOut(
      { spec: { as_of: asOf, book_id: bookId, currency: null } as never },
      options,
    ),
  );
  return { rows: data.rows ?? [], gaps: data.gaps ?? [] };
}

const ROLE_WORDS: Record<string, string> = {
  AR_CONTROL: "what customers owe",
  AP_CONTROL: "what you owe vendors",
  CUSTOMER_ADVANCE: "customer advances",
  VENDOR_ADVANCE: "vendor advances",
};

/** What was left out of the check, in words. */
export function gapWords(gap: TieOutGap): string {
  const about = ROLE_WORDS[gap.role] ?? "one of the control accounts";
  return gap.reason.startsWith("ambiguous_control_leg")
    ? `An entry for ${about} touches more than one control account, so it was not checked.`
    : `No account is set for ${about}, so it was not checked.`;
}
