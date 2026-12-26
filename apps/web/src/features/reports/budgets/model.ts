//! The budget grid as it is typed: one row for each account, one box for each
//! period. Amounts stay text; every total comes from the server.

import type {
  BudgetAccountType,
  BudgetGridLine,
  BudgetLineInput,
  BudgetStatus,
  FiscalPeriodRead,
} from "@finops/api-client";

import { workspaceKeys } from "../../../lib/query";

export const BUDGETS_HREF = "/app/tools/reports/budgets";
export const budgetHref = (id: string): string => `${BUDGETS_HREF}/${encodeURIComponent(id)}`;

export const budgetKeys = {
  all: (tenant: string) => [...workspaceKeys.reports(tenant), "budgets"] as const,
  list: (tenant: string) => [...budgetKeys.all(tenant), "list"] as const,
  one: (tenant: string, id: string, revision?: number) =>
    [...budgetKeys.all(tenant), "one", id, revision ?? "latest"] as const,
};

export const BUDGET_STATUS: Record<BudgetStatus, { label: string; tone: "neutral" | "success" }> = {
  DRAFT: { label: "Draft", tone: "neutral" },
  ACTIVE: { label: "Active", tone: "success" },
  RETIRED: { label: "Retired", tone: "neutral" },
};

export interface GridRow {
  account_id: string;
  account_number: string;
  account_name: string;
  account_type: BudgetAccountType;
  /** As typed, one for each period; empty is nothing. */
  amounts: string[];
}

/** `1500.0000` as `1500`, and nothing for zero: an empty box is easier to read
 * than a wall of zeros. Text in, text out. */
export function typed(amount: string): string {
  const text = amount.includes(".") ? amount.replace(/0+$/, "").replace(/\.$/, "") : amount;
  return /^-?0*$/.test(text) ? "" : text;
}

export const rowOf = (line: BudgetGridLine): GridRow => ({
  account_id: line.account_id,
  account_number: line.account_number,
  account_name: line.account_name,
  account_type: line.account_type,
  amounts: line.amounts.map(typed),
});

const AMOUNT = /^-?\d{1,20}(\.\d{1,4})?$/;
/** What a person may paste: spaces, and the grouping commas of a printed figure. */
export const cleaned = (text: string): string => text.replace(/[\s,]/g, "");
export const badAmount = (text: string): boolean =>
  cleaned(text) !== "" && !AMOUNT.test(cleaned(text));

/** The lines to send, or `null` while a box holds something that is no amount. */
export function toLines(rows: readonly GridRow[]): BudgetLineInput[] | null {
  if (rows.some((row) => row.amounts.some(badAmount))) return null;
  return rows.map((row) => ({
    account_id: row.account_id,
    amounts: row.amounts.map((amount) => cleaned(amount) || "0"),
  }));
}

/** The first amount typed, in every box after it. */
export function carriedAcross(row: GridRow): GridRow {
  const first = row.amounts.findIndex((amount) => cleaned(amount) !== "");
  if (first < 0) return row;
  return {
    ...row,
    amounts: row.amounts.map((amount, index) => (index < first ? amount : row.amounts[first]!)),
  };
}

/** Rows by account number, income first. */
export function ordered(rows: readonly GridRow[]): GridRow[] {
  return [...rows].sort(
    (a, b) =>
      Number(a.account_type === "EXPENSE") - Number(b.account_type === "EXPENSE") ||
      a.account_number.localeCompare(b.account_number, undefined, { numeric: true }),
  );
}

export interface FiscalYear {
  id: string;
  code: string;
  start: string;
  end: string;
  periods: { name: string; start: string; end: string }[];
}

/** The fiscal years the books have, newest first, from their periods. */
export function fiscalYears(periods: readonly FiscalPeriodRead[]): FiscalYear[] {
  const years = new Map<string, FiscalYear>();
  for (const period of [...periods].sort((a, b) => a.start_date.localeCompare(b.start_date))) {
    const entry = { name: period.name, start: period.start_date, end: period.end_date };
    const year = years.get(period.fiscal_year_id);
    if (year) {
      year.periods.push(entry);
      if (period.end_date > year.end) year.end = period.end_date;
    } else {
      years.set(period.fiscal_year_id, {
        id: period.fiscal_year_id,
        code: period.year_code,
        start: period.start_date,
        end: period.end_date,
        periods: [entry],
      });
    }
  }
  return [...years.values()].sort((a, b) => b.start.localeCompare(a.start));
}

/** The year today is in, else the newest. */
export const currentYear = (years: readonly FiscalYear[], today: string): FiscalYear | null =>
  years.find((year) => year.start <= today && today <= year.end) ?? years[0] ?? null;
