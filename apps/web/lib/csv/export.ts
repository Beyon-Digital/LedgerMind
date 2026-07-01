/**
 * CSV export — the `toCsv` serializer used by the `Selection_Bar`'s Export CSV
 * bulk action (Requirement 10.4).
 *
 * The load-bearing guarantee is **losslessness for monetary columns**: each
 * column supplies the exact cell string via its {@link CsvColumn.value}
 * accessor, and `toCsv` writes that string **verbatim** into the field. A
 * monetary column hands over its exact {@link MonetaryString} (for example
 * `"1200.0000"` or `"-3450.7500"`), so the exported CSV never rounds, groups,
 * reformats, or coerces the amount through a JavaScript `number`
 * (Requirements 2.1, 10.4).
 *
 * Fields are escaped per RFC 4180: a field containing a comma, a double quote,
 * or a line break is wrapped in double quotes with any embedded quote doubled.
 * Escaping only ever *wraps* a field — it never alters the character content —
 * so the exact monetary string is recoverable from the quoted field.
 */

/**
 * A single CSV column: a header label and a pure accessor returning the exact
 * cell string for a row. For a monetary column the accessor returns the row's
 * exact {@link MonetaryString} so the value is preserved verbatim on export.
 */
export interface CsvColumn<T> {
  /** The column header written on the first CSV line. */
  header: string;
  /**
   * Returns the exact cell string for `row`. Monetary columns return the
   * row's exact `MonetaryString`; the returned string is written verbatim
   * (aside from RFC 4180 quote-wrapping) with no reformatting.
   */
  value: (row: T) => string;
}

/** RFC 4180 record separator. */
const CRLF = "\r\n";

/**
 * Escapes a single CSV field per RFC 4180. A field is quoted iff it contains a
 * comma, a double quote, a carriage return, or a line feed; embedded double
 * quotes are escaped by doubling. Quoting wraps the field without changing its
 * character content, so a monetary string round-trips exactly.
 */
function escapeField(field: string): string {
  if (/[",\r\n]/.test(field)) {
    return `"${field.replace(/"/g, '""')}"`;
  }
  return field;
}

/**
 * Serializes `rows` to an RFC 4180 CSV string using `columns`.
 *
 * The first line is the header row (the `header` of each column); each
 * subsequent line is a row, with each field produced by that column's `value`
 * accessor and written verbatim (subject only to quote-wrapping). Records are
 * separated by CRLF. An empty `rows` array yields just the header line; an
 * empty `columns` array yields empty lines.
 *
 * Monetary columns retain their exact `MonetaryString` value (Requirement
 * 10.4).
 */
export function toCsv<T>(rows: readonly T[], columns: readonly CsvColumn<T>[]): string {
  const headerLine = columns.map((column) => escapeField(column.header)).join(",");
  const rowLines = rows.map((row) =>
    columns.map((column) => escapeField(column.value(row))).join(","),
  );
  return [headerLine, ...rowLines].join(CRLF);
}
