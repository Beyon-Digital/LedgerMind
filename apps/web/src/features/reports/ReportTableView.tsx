//! Renders a {@link ReportTable}: semantic table, row dividers only, right
//! aligned tabular numerals. Also the loading skeleton that matches it.

import { formatMoney } from "@finops/api-client";
import { Skeleton } from "@finops/ui/primitives";

import type { ReportRow, ReportTable } from "./model";

const rowClass = (strong: boolean): string =>
  `h-10 border-b ${strong ? "border-border-strong" : "border-border"}`;
const CELL = "px-3 text-sm text-text";

function cellClass(align: "right" | undefined, kind: ReportRow["kind"]): string {
  return [
    CELL,
    align === "right" ? "text-right tabular-nums whitespace-nowrap" : "text-left",
    kind === "total" ? "font-semibold" : "",
  ]
    .filter(Boolean)
    .join(" ");
}

export function ReportTableView({
  table,
  label,
  currency = null,
}: {
  /** The books' currency, for reports whose rows do not name one. */
  currency?: string | null;
  table: ReportTable;
  /** Accessible name for the table. */
  label: string;
}): React.JSX.Element {
  const span = table.columns.length;
  return (
    <div className="reports-table-wrap w-full overflow-x-auto">
      <table aria-label={label} className="w-full border-collapse text-sm">
        <thead>
          <tr className="h-10 border-b border-border-strong">
            {table.columns.map((column) => (
              <th
                key={column.label}
                scope="col"
                className={`px-3 text-sm font-medium text-text-2 ${
                  column.align === "right" ? "text-right" : "text-left"
                }`}
              >
                {column.label}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {table.rows.map((row, index) => {
            if (row.kind === "section" || row.kind === "note") {
              const text = row.cells.find((cell) => cell !== "") ?? "";
              return (
                <tr key={index} className={rowClass(false)}>
                  <td
                    colSpan={span}
                    className={`${CELL} ${
                      row.kind === "section" ? "font-semibold" : "text-text-2"
                    }`}
                  >
                    {text}
                  </td>
                </tr>
              );
            }
            return (
              <tr key={index} className={rowClass(row.kind === "total")}>
                {row.cells.map((cell, cellIndex) => (
                  <td
                    key={cellIndex}
                    className={cellClass(table.columns[cellIndex]?.align, row.kind)}
                  >
                    {table.columns[cellIndex]?.money
                      ? formatMoney(
                          cell,
                          table.currencyColumn === undefined
                            ? currency
                            : row.cells[table.currencyColumn],
                        )
                      : cell}
                  </td>
                ))}
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}

/** Placeholder rows in the same grid as the table, so nothing shifts when data arrives. */
export function ReportSkeleton({ columns = 3 }: { columns?: number }): React.JSX.Element {
  return (
    <div role="status" className="flex w-full flex-col">
      <span className="sr-only">Loading report</span>
      {Array.from({ length: 8 }, (_, row) => (
        <div
          key={row}
          data-testid="report-skeleton-row"
          className="flex h-10 items-center gap-4 border-b border-border px-3"
        >
          {Array.from({ length: columns }, (_, col) => (
            <Skeleton key={col} className={col === 0 ? "h-4 w-1/4" : "h-4 flex-1"} />
          ))}
        </div>
      ))}
    </div>
  );
}
