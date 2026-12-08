import * as React from "react";

import { cn } from "../lib/utils";
import { formatAmount } from "./report-format";

export interface ReportTableData {
  columns: readonly string[];
  rows: readonly (readonly string[])[];
}

export const REPORT_TABLE_MAX_ROWS = 50;
/** Taller than this and the header stays in view while the body scrolls. */
const STICKY_ABOVE_ROWS = 12;

const NUMBER = /^-?\d+(\.\d+)?$/;
/** The server's exact money rendering: four fractional digits. */
const MONEY = /^-?\d+\.\d{4}$/;

/** A column is numeric when every filled cell is a plain number. */
export function numericColumns(table: ReportTableData): boolean[] {
  return table.columns.map((_, c) => {
    const cells = table.rows.map((row) => row[c] ?? "").filter((cell) => cell !== "");
    return cells.length > 0 && cells.every((cell) => NUMBER.test(cell));
  });
}

/** The first rows of a table, as the cells it draws. */
export function visibleRows(table: ReportTableData): string[][] {
  return table.rows.slice(0, REPORT_TABLE_MAX_ROWS).map((row) => [...row]);
}

/** A compact table: numbers right-aligned in tabular figures, scrolling sideways
 * on a narrow screen. Money strings are formatted with `currency` when given;
 * anything else is shown as it came. */
export function ReportTable({
  title,
  table,
  currency = null,
  className,
}: {
  title?: string;
  table: ReportTableData;
  currency?: string | null;
  className?: string;
}): React.JSX.Element {
  const numeric = numericColumns(table);
  const rows = visibleRows(table);
  const tall = rows.length > STICKY_ABOVE_ROWS;
  return (
    <div
      data-slot="report-table"
      tabIndex={0}
      role="region"
      aria-label={title ? `${title}, table` : "Table"}
      className={cn(
        "max-w-full overflow-x-auto rounded-md",
        tall && "max-h-list overflow-y-auto",
        className,
      )}
    >
      <table className="w-full border-collapse text-sm">
        <thead className={cn(tall && "sticky top-0 bg-surface")}>
          <tr>
            {table.columns.map((column, c) => (
              <th
                key={c}
                scope="col"
                className={cn(
                  "h-10 border-0 border-b border-solid border-border-strong px-3 font-medium whitespace-nowrap text-text-2",
                  numeric[c] ? "text-right" : "text-left",
                )}
              >
                {column}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {rows.length === 0 ? (
            <tr>
              <td colSpan={Math.max(table.columns.length, 1)} className="h-10 px-3 text-text-3">
                No rows
              </td>
            </tr>
          ) : (
            rows.map((row, r) => (
              <tr key={r}>
                {table.columns.map((_, c) => {
                  const cell = row[c] ?? "";
                  const shown = currency && MONEY.test(cell) ? formatAmount(cell, currency) : cell;
                  return (
                    <td
                      key={c}
                      className={cn(
                        "h-10 border-0 border-b border-solid border-border px-3 text-text",
                        numeric[c] ? "text-right whitespace-nowrap tabular-nums" : "text-left",
                      )}
                    >
                      {shown}
                    </td>
                  );
                })}
              </tr>
            ))
          )}
        </tbody>
      </table>
    </div>
  );
}

/** Quote a CSV cell. A text cell that a spreadsheet would run as a formula gets a
 * leading apostrophe; plain numbers (including negatives) are left exact. */
function csvCell(cell: string): string {
  const guarded = /^[=+\-@\t\r]/.test(cell) && !NUMBER.test(cell) ? `'${cell}` : cell;
  return /[",\n\r]/.test(guarded) ? `"${guarded.replace(/"/g, '""')}"` : guarded;
}

/** The table as CSV text: header, then the same rows the table draws, with the
 * exact values the server sent. */
export function tableToCsv(table: ReportTableData): string {
  const lines = [table.columns, ...visibleRows(table)].map((row) => row.map(csvCell).join(","));
  return `${lines.join("\r\n")}\r\n`;
}
