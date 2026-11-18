//! CSV export of the rows already on screen. Cells are the exact strings the
//! report shows (money stays the four-decimal text the server sent, never a
//! number), every field is quoted, and text a spreadsheet could run as a
//! formula is defused.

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

/** Lower-case words joined by hyphens; safe in a file name. */
export function fileSlug(value: string): string {
  return (
    value
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, "-")
      .replace(/^-+|-+$/g, "") || "report"
  );
}

/** `profit-and-loss_2026-04-01_to_2026-11-30.csv`: the report and its period. */
export function csvFileName(
  report: string,
  period: { start: string; end: string } | { asOf: string },
  qualifier?: string,
): string {
  const when = "asOf" in period ? `as-at_${period.asOf}` : `${period.start}_to_${period.end}`;
  return [fileSlug(report), qualifier ? fileSlug(qualifier) : null, when]
    .filter((part): part is string => part !== null)
    .join("_")
    .concat(".csv");
}

const BYTE_ORDER_MARK = String.fromCharCode(0xfeff);

/** Hand the CSV to the browser as a download. A byte-order mark keeps non-ASCII names intact in Excel. */
export function downloadCsv(fileName: string, csv: string): void {
  const blob = new Blob([BYTE_ORDER_MARK, csv], { type: "text/csv;charset=utf-8" });
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = fileName;
  document.body.appendChild(link);
  link.click();
  link.remove();
  URL.revokeObjectURL(url);
}
