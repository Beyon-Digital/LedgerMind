import { cleanup, render } from "@testing-library/react";
import fc from "fast-check";
import { describe, it } from "vitest";

import { SelectionBar, selectionBarVisible } from "./selection-bar";
import type { CsvColumn } from "../lib/csv/export";
import { toCsv } from "../lib/csv/export";
import { asMonetary, type MonetaryString } from "../lib/money/decimal";

/**
 * Property-based test for Property 12 of the web-application spec.
 *
 * # Feature: web-application, Property 12: Selection bar visibility and lossless CSV export
 *
 * Two guarantees, exercised together over the same generated selection state:
 *
 * (a) *For any* row-selection state, the `Selection_Bar` reports the selected
 *     count and is visible iff the count is greater than zero (Req 10.2, 10.3).
 * (b) *For any* set of selected rows exported to CSV, every monetary column
 *     retains its exact `Monetary_String` (Req 10.4) — recovered by parsing the
 *     produced CSV back and comparing the monetary fields byte-for-byte.
 *
 * **Validates: Requirements 10.2, 10.3, 10.4**
 */

interface Row {
  description: string;
  debit: MonetaryString;
  credit: MonetaryString;
}

const columns: CsvColumn<Row>[] = [
  { header: "Description", value: (r) => r.description },
  { header: "Debit", value: (r) => r.debit },
  { header: "Credit", value: (r) => r.credit },
];

const digit = fc.constantFrom("0", "1", "2", "3", "4", "5", "6", "7", "8", "9");

const digitRun = (min: number, max: number): fc.Arbitrary<string> =>
  fc.array(digit, { minLength: min, maxLength: max }).map((ds) => ds.join(""));

/**
 * Valid `Monetary_String`s spanning the `NUMERIC(28,4)` domain: up to 24
 * integer digits and up to 4 fractional digits, both signs. Extreme magnitudes
 * and zero-fraction values are included.
 */
const monetaryArb: fc.Arbitrary<MonetaryString> = fc
  .tuple(fc.boolean(), digitRun(1, 24), digitRun(0, 4))
  .map(([negative, intPart, fracPart]) => {
    const body = fracPart.length > 0 ? `${intPart}.${fracPart}` : intPart;
    return asMonetary(negative ? `-${body}` : body);
  });

/**
 * Rows carry an arbitrary description (to exercise RFC 4180 escaping around the
 * monetary fields) plus two monetary columns whose exact values must survive
 * the round-trip.
 */
const rowArb: fc.Arbitrary<Row> = fc.record({
  description: fc.string(),
  debit: monetaryArb,
  credit: monetaryArb,
});

const rowsArb: fc.Arbitrary<Row[]> = fc.array(rowArb, {
  minLength: 0,
  maxLength: 20,
});

/**
 * RFC 4180 CSV parser recovering records/fields from `toCsv` output. Records
 * are CRLF-separated; a quoted field may contain commas, quotes (doubled), and
 * embedded line breaks. This is the inverse of `escapeField`, so a monetary
 * field is recovered exactly as it was written.
 */
function parseCsv(text: string): string[][] {
  const records: string[][] = [];
  let field = "";
  let record: string[] = [];
  let inQuotes = false;
  let i = 0;

  while (i < text.length) {
    const ch = text[i];
    if (inQuotes) {
      if (ch === '"') {
        if (text[i + 1] === '"') {
          field += '"';
          i += 2;
          continue;
        }
        inQuotes = false;
        i += 1;
        continue;
      }
      field += ch;
      i += 1;
      continue;
    }
    if (ch === '"') {
      inQuotes = true;
      i += 1;
      continue;
    }
    if (ch === ",") {
      record.push(field);
      field = "";
      i += 1;
      continue;
    }
    if (ch === "\r" && text[i + 1] === "\n") {
      record.push(field);
      records.push(record);
      field = "";
      record = [];
      i += 2;
      continue;
    }
    field += ch;
    i += 1;
  }

  record.push(field);
  records.push(record);
  return records;
}

describe("# Feature: web-application, Property 12: Selection bar visibility and lossless CSV export", () => {
  it("reports the selected count, is visible iff count > 0, and exports monetary columns losslessly", () => {
    fc.assert(
      fc.property(rowsArb, (rows) => {
        const count = rows.length;

        // --- (a) Selection_Bar visibility + count (Req 10.2, 10.3) ---------
        if (selectionBarVisible(count) !== count > 0) {
          return false;
        }

        const { container, unmount } = render(
          <SelectionBar selectedRows={rows} columns={columns} />,
        );
        try {
          const bar = container.querySelector("[data-selection-bar]");
          if (count > 0) {
            if (bar === null) {
              return false;
            }
            const countEl = container.querySelector("[data-selection-count]");
            if (countEl === null || countEl.textContent !== `${count} selected`) {
              return false;
            }
          } else if (bar !== null) {
            // Hidden at zero selection.
            return false;
          }
        } finally {
          unmount();
        }

        // --- (b) Lossless CSV export of monetary columns (Req 10.4) --------
        const csv = toCsv(rows, columns);
        const records = parseCsv(csv);

        // First record is the header; the remaining records align with rows.
        if (records.length !== rows.length + 1) {
          return false;
        }
        for (let r = 0; r < rows.length; r += 1) {
          const fields = records[r + 1]!;
          const row = rows[r]!;
          // Debit (index 1) and Credit (index 2) must be byte-for-byte exact.
          if (fields[1] !== (row.debit as string)) {
            return false;
          }
          if (fields[2] !== (row.credit as string)) {
            return false;
          }
        }

        return true;
      }),
      { numRuns: 100 },
    );

    cleanup();
  });
});
