import type { AiUsageRow } from "./types";

export const USAGE_CSV_HEADER = [
  "day",
  "model_id",
  "runs",
  "prompt_tokens",
  "completion_tokens",
  "credits",
] as const;

/** Quote a cell when it holds a comma, quote or line break. */
function quoted(value: string): string {
  return /[",\r\n]/.test(value) ? `"${value.replace(/"/g, '""')}"` : value;
}

/**
 * Free text from the server. A cell that starts with a formula character is prefixed with an
 * apostrophe so a spreadsheet shows it as text instead of running it.
 */
export function csvText(value: string): string {
  return quoted(/^[=+\-@\t\r]/.test(value) ? `'${value}` : value);
}

/** Counts and credit decimals are written exactly as received. */
function csvFigure(value: string | number | null | undefined): string {
  return quoted(value === null || value === undefined ? "" : String(value));
}

/** Header and one line per usage row. Credits stay the server's exact decimal strings. */
export function buildUsageCsv(rows: readonly AiUsageRow[]): string {
  const lines = [USAGE_CSV_HEADER.join(",")];
  for (const row of rows) {
    lines.push(
      [
        csvText(row.day),
        csvText(row.model_id ?? ""),
        csvFigure(row.runs),
        csvFigure(row.prompt_tokens),
        csvFigure(row.completion_tokens),
        csvFigure(row.credits),
      ].join(","),
    );
  }
  return `${lines.join("\r\n")}\r\n`;
}
