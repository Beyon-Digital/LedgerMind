//! A list as a CSV file: the columns on screen, in their order. Every value is
//! the server's own text. Money is never parsed, rounded or grouped.

import type { ListColumn } from "./columns";

const MONEY = /^-?\d+(\.\d+)?$/;
/** A spreadsheet runs text that starts like this as a formula. */
const FORMULA = /^[=+\-@\t\r]/;

function cell(value: string | number | null | undefined): string {
  const text = value == null ? "" : String(value);
  const safe = FORMULA.test(text) && !MONEY.test(text) ? `'${text}` : text;
  return /[",\r\n]/.test(safe) ? `"${safe.replace(/"/g, '""')}"` : safe;
}

export function toCsv<Row>(columns: ReadonlyArray<ListColumn<Row>>, rows: readonly Row[]): string {
  const fields = columns.flatMap((column) => column.csv ?? []);
  return [
    fields.map((field) => cell(field.label)),
    ...rows.map((row) => fields.map((field) => cell(field.value(row)))),
  ]
    .map((line) => `${line.join(",")}\r\n`)
    .join("");
}

/** Hand the file to the browser. The mark at the front tells Excel it is UTF-8. */
export function downloadCsv(name: string, csv: string): void {
  const url = URL.createObjectURL(new Blob(["\uFEFF", csv], { type: "text/csv;charset=utf-8" }));
  const link = document.createElement("a");
  link.href = url;
  link.download = `${name}.csv`;
  document.body.append(link);
  link.click();
  link.remove();
  setTimeout(() => URL.revokeObjectURL(url), 0);
}
