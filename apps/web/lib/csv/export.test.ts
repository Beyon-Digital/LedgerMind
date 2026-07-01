import { describe, expect, it } from "vitest";

import { toCsv, type CsvColumn } from "./export";
import { asMonetary, type MonetaryString } from "../money/decimal";

/**
 * Unit tests for the `toCsv` serializer (Requirement 10.4).
 *
 * These cover the header/row layout, RFC 4180 escaping (commas, quotes, line
 * breaks), and the load-bearing guarantee that monetary columns keep their
 * exact `MonetaryString` value verbatim. The exhaustive lossless-CSV property
 * lives in task 11.2.
 */

interface LedgerRow {
  description: string;
  debit: MonetaryString;
  credit: MonetaryString;
}

const columns: CsvColumn<LedgerRow>[] = [
  { header: "Description", value: (r) => r.description },
  { header: "Debit", value: (r) => r.debit },
  { header: "Credit", value: (r) => r.credit },
];

describe("toCsv", () => {
  it("writes a header line followed by one line per row", () => {
    const rows: LedgerRow[] = [
      { description: "Opening", debit: asMonetary("1200.0000"), credit: asMonetary("0.0000") },
      { description: "Payment", debit: asMonetary("0.0000"), credit: asMonetary("450.5000") },
    ];

    const csv = toCsv(rows, columns);

    expect(csv).toBe(
      [
        "Description,Debit,Credit",
        "Opening,1200.0000,0.0000",
        "Payment,0.0000,450.5000",
      ].join("\r\n"),
    );
  });

  it("emits only the header line for an empty row set", () => {
    expect(toCsv([], columns)).toBe("Description,Debit,Credit");
  });

  it("preserves each monetary column as its exact MonetaryString verbatim", () => {
    const rows: LedgerRow[] = [
      {
        description: "Big",
        debit: asMonetary("-1234567890123456789012.3456"),
        credit: asMonetary("0.0001"),
      },
    ];

    const csv = toCsv(rows, columns);
    const dataLine = csv.split("\r\n")[1];

    // The exact strings appear verbatim — no rounding, grouping, or float coercion.
    expect(dataLine).toContain("-1234567890123456789012.3456");
    expect(dataLine).toContain("0.0001");
  });

  it("quotes and escapes fields containing commas, quotes, or newlines (RFC 4180)", () => {
    const rows: LedgerRow[] = [
      {
        description: 'Invoice "A", line\nbreak',
        debit: asMonetary("10.0000"),
        credit: asMonetary("0.0000"),
      },
    ];

    const csv = toCsv(rows, columns);
    const dataLine = csv.split("\r\n").slice(1).join("\r\n");

    // Embedded quotes are doubled and the whole field is wrapped in quotes.
    expect(dataLine).toContain('"Invoice ""A"", line\nbreak"');
    // The monetary fields, needing no escaping, stay bare and exact.
    expect(dataLine).toContain(",10.0000,0.0000");
  });

  it("yields empty lines when there are no columns", () => {
    expect(toCsv([{}, {}], [] as CsvColumn<Record<string, never>>[])).toBe("\r\n\r\n");
  });
});
