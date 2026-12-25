//! A report table as the text of a CSV: the form the server's own export must
//! match, cell for cell. Cells are the exact strings the report shows (money
//! stays the four-decimal text the server sent, never a number), every field is
//! quoted, and text a spreadsheet could run as a formula is defused. The file a
//! person downloads is the server's; `fixtures.test.ts` holds the two together.

import type { ReportTable } from "./model";

/** A plain amount such as `-12.5000`: cannot be a formula, so it is exported untouched. */
const PLAIN_AMOUNT = /^-?\d+(\.\d+)?$/;
/** Characters that make Excel, Sheets and Numbers treat a cell as a formula. */
const FORMULA_LEAD = /^[=+\-@\t\r]/;

/** Escape one cell: formula guard first, then quote and double any quote. */
export function csvCell(value: string): string {
  const guarded = !PLAIN_AMOUNT.test(value) && FORMULA_LEAD.test(value) ? `'${value}` : value;
  return `"${guarded.replace(/"/g, '""')}"`;
}

/** Header row plus the rows, comma separated, CRLF line ends. */
export function toCsv(columns: readonly string[], rows: ReadonlyArray<readonly string[]>): string {
  return [columns, ...rows].map((line) => line.map(csvCell).join(",")).join("\r\n") + "\r\n";
}

/** The table as it appears on screen: its column labels, then every row's cells. */
export function tableToCsv(table: ReportTable): string {
  return toCsv(
    table.columns.map((c) => c.label),
    table.rows.map((row) => row.cells),
  );
}
