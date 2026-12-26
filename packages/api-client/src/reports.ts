//! Reports added after the generated client (spec
//! `.kiro/specs/suite-docs-email-reports/`, sections 9 and 10): the cash-flow
//! statement, the class each account has on it, and report files. Money is a
//! decimal string with four digits, never a number.

import { financeV2Api, unwrapV2Read } from "./finance-v2";
import type {
  JsonValue,
  MoneyString,
  UuidString,
} from "./finance-v2.generated";
import { rawRequest, requestJson } from "./http";
import { recordedResult } from "./receipt";
import type { CallOptions } from "./http";

/** `CASH` is money itself; the others are the statement's sections. */
export const CASH_CLASSES = [
  "CASH",
  "OPERATING",
  "INVESTING",
  "FINANCING",
] as const;
export type CashClass = (typeof CASH_CLASSES)[number];

/** Why an account has its class. Everything but `CHOSEN` is a default. */
export type CashClassSource =
  | "CHOSEN"
  | "BANK_ACCOUNT"
  | "FIXED_ASSET"
  | "ACCUMULATED_DEPRECIATION"
  | "EQUITY"
  | "OTHER_BALANCE";

export interface CashFlowLine {
  account_id: UuidString;
  account_number: string;
  account_name: string;
  source: CashClassSource;
  /** Positive brought money in. */
  amount: MoneyString;
}

export interface CashFlowSection {
  lines: CashFlowLine[];
  /** For operating activities this includes the net profit. */
  total: MoneyString;
}

export interface CashFlowStatement {
  start: string;
  end: string;
  /** The books' own currency; every amount is in it, by accounting date. */
  currency: string;
  net_profit: MoneyString;
  operating: CashFlowSection;
  investing: CashFlowSection;
  financing: CashFlowSection;
  net_change: MoneyString;
  cash_at_start: MoneyString;
  cash_at_end: MoneyString;
  /** False only when the books themselves do not balance. */
  reconciles: boolean;
  cash_accounts: {
    account_id: UuidString;
    account_number: string;
    account_name: string;
    opening: MoneyString;
    closing: MoneyString;
  }[];
  /** Accounts on the statement whose class nobody chose. */
  defaulted_accounts: {
    account_id: UuidString;
    account_number: string;
    account_name: string;
    cash_class: CashClass;
    source: CashClassSource;
  }[];
}

export interface AccountCashClass {
  account_id: UuidString;
  account_number: string;
  account_name: string;
  account_type: string;
  cash_class: CashClass;
  source: CashClassSource;
}

/** A report as one table: what the screen draws and the server writes to a
 * file. The same shape as the web's own report tables. */
export interface ReportFileTable {
  columns: { label: string; align?: "right"; money?: true }[];
  rows: { kind: "section" | "line" | "total" | "note"; cells: string[] }[];
}

const AMOUNT_COLUMNS: ReportFileTable["columns"] = [
  { label: "Account" },
  { label: "Name" },
  { label: "Amount", align: "right", money: true },
];

/** The statement as the exported file lays it out; `null` when nothing moved. */
export function cashFlowTable(data: CashFlowStatement): ReportFileTable | null {
  const sections = [
    [data.operating, "operating activities"],
    [data.investing, "investing activities"],
    [data.financing, "financing activities"],
  ] as const;
  if (
    sections.every(([section]) => section.lines.length === 0) &&
    data.cash_accounts.length === 0 &&
    data.net_profit === "0.0000"
  )
    return null;
  const rows: ReportFileTable["rows"] = [];
  for (const [section, name] of sections) {
    const title = `${name.charAt(0).toUpperCase()}${name.slice(1)}`;
    rows.push({ kind: "section", cells: [title, "", ""] });
    if (section === data.operating)
      rows.push({ kind: "line", cells: ["", "Net profit", data.net_profit] });
    for (const line of section.lines)
      rows.push({
        kind: "line",
        cells: [line.account_number, line.account_name, line.amount],
      });
    rows.push({
      kind: "total",
      cells: ["", `Net cash from ${name}`, section.total],
    });
  }
  rows.push(
    { kind: "total", cells: ["", "Net change in cash", data.net_change] },
    { kind: "line", cells: ["", "Cash at the start", data.cash_at_start] },
    { kind: "total", cells: ["", "Cash at the end", data.cash_at_end] },
  );
  return { columns: AMOUNT_COLUMNS, rows };
}

export type ReportFormat = "csv" | "pdf";

/** Which report, and what it covers. */
export type ReportFileRequest =
  | {
      report: "income_statement" | "trial_balance" | "cash_flow";
      start: string;
      end: string;
    }
  | {
      report: "customer_statement" | "vendor_statement";
      start: string;
      end: string;
      party_id: UuidString;
    }
  | {
      report: "balance_sheet" | "ar_aging" | "ap_aging" | "control_tie_out";
      as_of: string;
    }
  | {
      report: "budget_vs_actual";
      budget_id: UuidString;
      /** The latest unless given. */
      revision?: string;
      /** Places in the year, from 1. */
      from_period?: string;
      to_period?: string;
    };

export interface ReportFile {
  file_name: string;
  content_type: string;
  blob: Blob;
}

/** One of the reads under `reads/reporting/`. */
export async function readReport<T>(
  name: string,
  params: Record<string, string | undefined>,
  options: CallOptions,
): Promise<T> {
  const query = new URLSearchParams();
  for (const [key, value] of Object.entries(params))
    if (value !== undefined) query.set(key, value);
  const text = query.toString();
  return unwrapV2Read<T>(
    await requestJson<JsonValue>(
      `/api/v2/finance/reads/reporting/${name}${text ? `?${text}` : ""}`,
      {},
      options,
    ),
  );
}

export const reports = {
  /** By the indirect method, for the first to the last day, both included. */
  cashFlow: (
    range: { start: string; end: string },
    options: CallOptions = {},
  ): Promise<CashFlowStatement> =>
    readReport<CashFlowStatement>("cash_flow", { ...range }, options),

  /** Every balance-sheet account with its class. */
  cashClasses: async (options: CallOptions = {}): Promise<AccountCashClass[]> =>
    (
      await readReport<{ items: AccountCashClass[] }>(
        "list_cash_classes",
        {},
        options,
      )
    ).items,

  /** Changes how every period reads, past ones included. */
  setCashClass: async (
    input: { account_id: UuidString; cash_class: CashClass },
    key: string,
    options: CallOptions = {},
  ): Promise<void> => {
    recordedResult(
      await financeV2Api.commandWithRecovery(
        "reporting.cash_flow.classify",
        { ...input },
        key,
        options,
      ),
    );
  },

  /** The whole report as a file, with exactly the cells the screen shows. Refused
   * with `nothing_to_export` when the report is empty, `export_too_large` past
   * 10,000 rows (offer a shorter period), and `unsupported_glyphs` for a PDF with
   * a name its font cannot draw (offer CSV). */
  file: async (
    request: ReportFileRequest,
    format: ReportFormat,
    options: CallOptions = {},
  ): Promise<ReportFile> => {
    const query = new URLSearchParams();
    for (const [name, value] of Object.entries({ ...request, format }))
      if (value !== undefined) query.set(name, value);
    const response = await rawRequest(
      `/api/v2/finance/reads/reporting/export?${query.toString()}`,
      {},
      options,
    );
    const name = /filename="([^"]+)"/.exec(
      response.headers.get("content-disposition") ?? "",
    );
    return {
      file_name: name?.[1] ?? `${request.report}.${format}`,
      content_type:
        response.headers.get("content-type") ?? "application/octet-stream",
      blob: await response.blob(),
    };
  },
};
