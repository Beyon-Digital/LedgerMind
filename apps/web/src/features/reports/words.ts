//! What a report or a budget was refused for, as a sentence. Never a code.

import { ApiError, type CashClass, type CashClassSource } from "@finops/api-client";

/** The server's reason alone: "[FORBIDDEN] reason (403)" is "reason". */
const reasonOf = (error: unknown): string =>
  (error instanceof Error ? error.message : "")
    .replace(/^\[[A-Z0-9_]+\]\s*/, "")
    .replace(/\s*\(\d{3}\)\s*$/, "")
    .trim();

const count = (text: string | undefined): string => Number(text ?? 0).toLocaleString("en");

/** The PDF's font has no letters for a name in the report; a CSV holds any. */
export const pdfCannotDraw = (error: unknown): boolean =>
  /unsupported_glyphs/.test(reasonOf(error));

/** Why a report file was not made. */
export function exportRefusal(error: unknown): string {
  const reason = reasonOf(error);
  const tooLarge = /export_too_large(?::max:(\d+))?/.exec(reason);
  if (tooLarge)
    return `This report has more than ${count(tooLarge[1] ?? "10000")} rows. Choose a shorter period.`;
  if (pdfCannotDraw(error))
    return "A name in this report uses letters the PDF can’t draw. A CSV can hold them.";
  if (/nothing_to_export/.test(reason)) return "There is nothing in this report to export.";
  if (/capability:|scope:/.test(reason) || (error instanceof ApiError && error.status === 403))
    return "Your role here can’t export reports.";
  return "The file could not be made. Try again.";
}

const BUDGET_RULES: ReadonlyArray<
  readonly [RegExp, string | ((found: RegExpExecArray) => string)]
> = [
  [/budget_name_taken/, "A budget for this year already has that name."],
  [/budget_name_invalid/, "Enter a name."],
  [/budget_needs_a_line/, "Add at least one account."],
  [
    /budget_too_many_accounts:max:(\d+)/,
    (found) => `A budget holds at most ${found[1]} accounts. Remove some.`,
  ],
  [/budget_account_not_income_or_expense/, "Only income and expense accounts can be budgeted."],
  [/budget_account_twice/, "An account is in the budget twice. Remove one."],
  [/budget_needs_one_amount_per_period/, "Every account needs an amount for each period."],
  [/budget_amount_invalid/, "Use amounts with at most 4 decimal places."],
  [/budget_retired/, "This budget is retired and can’t change."],
  [/budget_is:/, "This budget’s status changed. Reload it."],
  [/no_prior_fiscal_year/, "There is no earlier year in these books to start from."],
  [/uplift_out_of_range/, "Enter a change between -100% and 1000%."],
  [/periods_out_of_range/, "Choose periods within the year."],
  [/period_ends_before_it_starts/, "The end is before the start."],
  [/not_a_balance_sheet_account/, "Only balance sheet accounts have a place here."],
  [/capability:|scope:/, "Your role here can’t change this."],
];

/** Somebody saved a newer revision first. */
export const isStale = (error: unknown): boolean =>
  error instanceof ApiError &&
  (error.code === "VERSION_CONFLICT" || /VERSION_CONFLICT|version_conflict/.test(error.message));

/** Why a budget or a cash class was refused. */
export function budgetRefusal(error: unknown): string {
  if (isStale(error)) return "Someone saved this budget since you opened it. Reload it.";
  const reason = reasonOf(error);
  for (const [pattern, words] of BUDGET_RULES) {
    const found = pattern.exec(reason);
    if (found) return typeof words === "string" ? words : words(found);
  }
  if (error instanceof ApiError && error.status === 403) return "Your role here can’t change this.";
  return "That did not go through. Try again.";
}

export const CASH_CLASS_LABELS: Record<CashClass, string> = {
  CASH: "Cash",
  OPERATING: "Operating activities",
  INVESTING: "Investing activities",
  FINANCING: "Financing activities",
};

/** Why an account has the place it has. */
export const CASH_SOURCE_WORDS: Record<CashClassSource, string> = {
  CHOSEN: "Chosen by you",
  BANK_ACCOUNT: "A bank account",
  FIXED_ASSET: "A fixed asset",
  ACCUMULATED_DEPRECIATION: "Wear on fixed assets",
  EQUITY: "Equity",
  OTHER_BALANCE: "Nothing says otherwise",
};
