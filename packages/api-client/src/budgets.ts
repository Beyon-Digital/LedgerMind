//! Budgets for income and spending, and the books against them (spec
//! `.kiro/specs/suite-docs-email-reports/`, section 11). One amount for each
//! account and fiscal period, in the books' currency and in the account's
//! natural sign: income as income, spending as spending. Money is a decimal
//! string with at most four fractional digits, and every total comes from the
//! server.
//!
//! A change is a new revision with the whole set of lines. Send the revision the
//! person saw: a stale one is refused with a version conflict.

import { financeV2Api, unwrapV2Read } from "./finance-v2";
import type {
  JsonValue,
  MoneyString,
  UuidString,
} from "./finance-v2.generated";
import { requestJson } from "./http";
import type { CallOptions } from "./http";
import { recordedResult } from "./receipt";
import { readReport, type ReportFileTable } from "./reports";

/** The most accounts one budget holds. */
export const MAX_BUDGET_ACCOUNTS = 100;

export type BudgetStatus = "DRAFT" | "ACTIVE" | "RETIRED";
export type BudgetAccountType = "REVENUE" | "EXPENSE";

export interface BudgetSummary {
  budget_id: UuidString;
  name: string;
  book_id: UuidString;
  fiscal_year_id: UuidString;
  fiscal_year: string;
  start_date: string;
  end_date: string;
  currency: string;
  status: BudgetStatus;
  /** The latest. */
  revision: number;
  revised_at: string;
  revised_by_id: UuidString;
  created_at: string;
  revenue_total: MoneyString;
  expense_total: MoneyString;
  net_total: MoneyString;
  account_count: number;
}

export interface BudgetPeriod {
  period_id: UuidString;
  /** Its number in the book; not its place in the year. */
  seq: number;
  name: string;
  start: string;
  /** The last day. */
  end: string;
}

export interface BudgetAmounts {
  /** One for each period, in order. */
  amounts: MoneyString[];
  total: MoneyString;
}

export interface BudgetGridLine extends BudgetAmounts {
  account_id: UuidString;
  account_number: string;
  account_name: string;
  account_type: BudgetAccountType;
}

export interface BudgetGrid {
  periods: BudgetPeriod[];
  lines: BudgetGridLine[];
  totals: {
    revenue: BudgetAmounts;
    expense: BudgetAmounts;
    net: BudgetAmounts;
  };
}

export interface Budget extends Omit<BudgetSummary, "revision">, BudgetGrid {
  /** The one shown. */
  revision: number;
  latest_revision: number;
  revisions: {
    revision: number;
    lines_digest: string;
    created_at: string;
    created_by_id: UuidString;
  }[];
}

export interface BudgetPrefill extends BudgetGrid {
  from_fiscal_year: string;
  account_limit: number;
}

export interface BudgetLineInput {
  account_id: UuidString;
  /** One for each period of the year, in order. */
  amounts: MoneyString[];
}

export interface BudgetImportPreview {
  /** What is wrong with the file as a whole, in words. */
  file_problems: string[];
  ignored_columns: string[];
  counts: { add: number; invalid: number };
  rows: {
    /** As a spreadsheet numbers it. */
    row: number;
    account_number: string;
    account_id: UuidString | null;
    account_name: string | null;
    action: "add" | "invalid";
    problem: string | null;
  }[];
  /** The good rows, ready for the grid. */
  lines: BudgetLineInput[];
  can_apply: boolean;
}

export type BudgetOutcome = "FAVOURABLE" | "UNFAVOURABLE" | "ON_BUDGET";

export const BUDGET_OUTCOME_WORDS: Record<BudgetOutcome, string> = {
  FAVOURABLE: "Favourable",
  UNFAVOURABLE: "Unfavourable",
  ON_BUDGET: "On budget",
};

export interface BudgetCell {
  budget: MoneyString;
  actual: MoneyString;
  /** Actual less budget. */
  variance: MoneyString;
  /** To two places, without a sign for percent; `null` when nothing was budgeted. */
  variance_percent: string | null;
  outcome: BudgetOutcome;
}

export interface BudgetCells {
  /** One for each period of the range. */
  periods: BudgetCell[];
  total: BudgetCell;
}

export interface BudgetVsActual {
  budget_id: UuidString;
  name: string;
  revision: number;
  latest_revision: number;
  status: BudgetStatus;
  currency: string;
  fiscal_year: string;
  start: string;
  end: string;
  periods: BudgetPeriod[];
  /** Every budgeted account, and every other one with activity. */
  accounts: (BudgetCells & {
    account_id: UuidString;
    account_number: string;
    account_name: string;
    account_type: BudgetAccountType;
  })[];
  totals: { revenue: BudgetCells; expense: BudgetCells; net: BudgetCells };
}

export interface BudgetComparison {
  budget_id: UuidString;
  /** The latest unless given. */
  revision?: number;
  /** Places in the year, from 1. */
  from_period?: number;
  to_period?: number;
}

/** The comparison as the exported file lays it out, over the whole range;
 * `null` when there is nothing in it. */
export function budgetTable(data: BudgetVsActual): ReportFileTable | null {
  if (data.accounts.length === 0) return null;
  const figures = (cell: BudgetCell): string[] => [
    cell.budget,
    cell.actual,
    cell.variance,
    cell.variance_percent ?? "",
    BUDGET_OUTCOME_WORDS[cell.outcome],
  ];
  const rows: ReportFileTable["rows"] = [];
  for (const [type, heading, total] of [
    ["REVENUE", "Revenue", data.totals.revenue],
    ["EXPENSE", "Expenses", data.totals.expense],
  ] as const) {
    rows.push({ kind: "section", cells: [heading, "", "", "", "", "", ""] });
    for (const account of data.accounts)
      if (account.account_type === type)
        rows.push({
          kind: "line",
          cells: [
            account.account_number,
            account.account_name,
            ...figures(account.total),
          ],
        });
    rows.push({
      kind: "total",
      cells: ["", `Total ${heading.toLowerCase()}`, ...figures(total.total)],
    });
  }
  rows.push({
    kind: "total",
    cells: ["", "Net income", ...figures(data.totals.net.total)],
  });
  return {
    columns: [
      { label: "Account" },
      { label: "Name" },
      { label: "Budget", align: "right", money: true },
      { label: "Actual", align: "right", money: true },
      { label: "Variance", align: "right", money: true },
      { label: "Variance %", align: "right" },
      { label: "Result" },
    ],
    rows,
  };
}

/** A read whose question does not fit a query string. It writes nothing. */
async function ask<T>(
  name: string,
  body: Record<string, unknown>,
  options: CallOptions,
): Promise<T> {
  return unwrapV2Read<T>(
    await requestJson<JsonValue>(
      `/api/v2/finance/reads/reporting/${name}`,
      { method: "POST", body: JSON.stringify(body) },
      options,
    ),
  );
}

async function run(
  operation: string,
  payload: Record<string, JsonValue>,
  key: string,
  options: CallOptions,
): Promise<BudgetSummary> {
  const done = await financeV2Api.commandWithRecovery(
    operation,
    payload,
    key,
    options,
  );
  return recordedResult<BudgetSummary>(done);
}

const linesJson = (lines: readonly BudgetLineInput[]): JsonValue =>
  lines.map((l) => ({ account_id: l.account_id, amounts: [...l.amounts] }));

export const budgets = {
  list: async (options: CallOptions = {}): Promise<BudgetSummary[]> =>
    (await readReport<{ items: BudgetSummary[] }>("list_budgets", {}, options))
      .items,

  get: (
    budgetId: UuidString,
    revision?: number,
    options: CallOptions = {},
  ): Promise<Budget> =>
    readReport<Budget>(
      "get_budget",
      { budget_id: budgetId, revision: revision?.toString() },
      options,
    ),

  compare: (
    params: BudgetComparison,
    options: CallOptions = {},
  ): Promise<BudgetVsActual> =>
    readReport<BudgetVsActual>(
      "budget_vs_actual",
      {
        budget_id: params.budget_id,
        revision: params.revision?.toString(),
        from_period: params.from_period?.toString(),
        to_period: params.to_period?.toString(),
      },
      options,
    ),

  /** Last year's income and spending as a first draft, raised by `uplift`
   * percent. Refused with `no_prior_fiscal_year` when the books start here. */
  prefill: (
    params: { fiscal_year_id: UuidString; uplift?: string },
    options: CallOptions = {},
  ): Promise<BudgetPrefill> =>
    readReport<BudgetPrefill>("budget_prefill", { ...params }, options),

  /** The totals of a grid that is not saved, after the checks saving makes. */
  preview: (
    input: { fiscal_year_id: UuidString; lines: BudgetLineInput[] },
    options: CallOptions = {},
  ): Promise<BudgetGrid> => ask<BudgetGrid>("preview_budget", input, options),

  /** Read a CSV: an `Account number` column and one for each period, named as
   * the period (`2026-04`) or its month (`Apr 2026`). */
  previewImport: (
    input: { fiscal_year_id: UuidString; csv: string },
    options: CallOptions = {},
  ): Promise<BudgetImportPreview> =>
    ask<BudgetImportPreview>("preview_budget_import", input, options),

  create: (
    input: {
      name: string;
      fiscal_year_id: UuidString;
      lines: BudgetLineInput[];
    },
    key: string,
    options: CallOptions = {},
  ): Promise<BudgetSummary> =>
    run(
      "reporting.budget.create",
      { ...input, lines: linesJson(input.lines) },
      key,
      options,
    ),

  revise: (
    input: {
      budget_id: UuidString;
      expected_revision: number;
      lines: BudgetLineInput[];
    },
    key: string,
    options: CallOptions = {},
  ): Promise<BudgetSummary> =>
    run(
      "reporting.budget.revise",
      { ...input, lines: linesJson(input.lines) },
      key,
      options,
    ),

  /** Draft to active, then active to retired. Neither can be undone. */
  setStatus: (
    input: {
      budget_id: UuidString;
      expected_revision: number;
      status: "ACTIVE" | "RETIRED";
    },
    key: string,
    options: CallOptions = {},
  ): Promise<BudgetSummary> =>
    run("reporting.budget.set_status", { ...input }, key, options),
};
