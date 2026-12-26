import { describe, expect, it } from "vitest";

import {
  INLINE_LIMIT_BYTES,
  MAX_COLUMN_CHANGES,
  MAX_FILE_BYTES,
  appendNewlines,
  buildCsvMapping,
  csvSetupProblem,
  defaultCsvSetup,
  detectDelimiter,
  firstLine,
  formatFromHead,
  formatFromName,
  guessColumns,
  guessOfxVersion,
  parseHeaders,
  reviewCounts,
  rowStateText,
  splitCsvLine,
  stagePath,
  type CsvSetup,
  type StagedRow,
} from "./bankingImport";

describe("stagePath", () => {
  it("sends files up to 8 KiB inline and larger ones through evidence", () => {
    expect(stagePath(1)).toBe("inline");
    expect(stagePath(INLINE_LIMIT_BYTES)).toBe("inline");
    expect(stagePath(INLINE_LIMIT_BYTES + 1)).toBe("evidence");
    expect(stagePath(MAX_FILE_BYTES)).toBe("evidence");
    expect(stagePath(MAX_FILE_BYTES + 1)).toBe("too_large");
  });
});

describe("header detection", () => {
  it("reads the first line without a byte-order mark", () => {
    expect(firstLine("\uFEFFDate,Amount\r\n2026-01-01,5")).toBe("Date,Amount");
    expect(firstLine("Date,Amount")).toBe("Date,Amount");
  });

  it("detects the delimiter from the header line", () => {
    expect(detectDelimiter("Date,Description,Amount")).toBe(",");
    expect(detectDelimiter("Date;Description;Amount")).toBe(";");
    expect(detectDelimiter("Date\tDescription\tAmount")).toBe("\t");
    expect(detectDelimiter("Date")).toBe(",");
  });

  it("splits quoted cells and drops blank and repeated names", () => {
    expect(splitCsvLine('Date,"Paid, out",Amount', ",")).toEqual(["Date", "Paid, out", "Amount"]);
    expect(parseHeaders("Date,,Amount,Date", ",")).toEqual(["Date", "Amount"]);
  });

  it("picks obvious columns and leaves the rest for the person", () => {
    const guessed = guessColumns(["Posting Date", "Narrative", "Amount", "Ref no", "Balance"]);
    expect(guessed.amountStyle).toBe("SIGNED");
    expect(guessed.columns).toMatchObject({
      date: "Posting Date",
      description: "Narrative",
      amount: "Amount",
      reference: "Ref no",
      debit: "",
      credit: "",
    });
  });

  it("switches to separate debit and credit when there is no amount column", () => {
    const guessed = guessColumns(["Date", "Details", "Debit", "Credit"]);
    expect(guessed.amountStyle).toBe("SPLIT");
    expect(guessed.columns).toMatchObject({ date: "Date", debit: "Debit", credit: "Credit" });
  });
});

describe("file format", () => {
  it("reads the format from the file name", () => {
    expect(formatFromName("March.CSV")).toBe("CSV");
    expect(formatFromName("export.qfx")).toBe("QFX");
    expect(formatFromName("export.ofx")).toBe("OFX");
    expect(formatFromName("a.940")).toBe("MT940");
    expect(formatFromName("a.STA")).toBe("MT940");
    expect(formatFromName("a.xml")).toBe("CAMT053");
    expect(formatFromName("statement.pdf")).toBeNull();
  });

  it("reads the format from the text before the name", () => {
    expect(formatFromHead("{4:\r\n:20:A\r\n:60F:C240304EUR1,00")).toBe("MT940");
    expect(
      formatFromHead('<Document xmlns="urn:iso:std:iso:20022:tech:xsd:camt.053.001.02">'),
    ).toBe("CAMT053");
    expect(formatFromHead('<?xml version="1.0"?><?OFX OFXHEADER="200"?>')).toBe("OFX");
    expect(formatFromHead("Date,Memo,Amount")).toBeNull();
  });

  it("defaults the OFX version from the file head", () => {
    expect(guessOfxVersion('<?xml version="1.0"?><OFX>')).toBe(2);
    expect(guessOfxVersion("OFXHEADER:100\nDATA:OFXSGML")).toBe(1);
  });
});

describe("CSV mapping payload", () => {
  const signed: CsvSetup = {
    ...defaultCsvSetup(),
    dateFormat: "%d/%m/%Y",
    columns: {
      date: "Date",
      amount: "Amount",
      debit: "",
      credit: "",
      description: "Memo",
      reference: "",
      payee: "",
      currency: "",
    },
  };

  it("builds the signed-amount mapping with the sign rule", () => {
    expect(buildCsvMapping(signed, "INR")).toEqual({
      encoding: "utf-8",
      delimiter: ",",
      has_header: true,
      date_format: "%d/%m/%Y",
      decimal_separator: ".",
      amount_mode: "SIGNED",
      sign_rule: { negative_is_debit: true },
      columns: { booking_date: "Date", amount: "Amount", description: "Memo" },
      currency_default: "INR",
    });
  });

  it("builds the split mapping without a sign rule", () => {
    const split: CsvSetup = {
      ...signed,
      delimiter: ";",
      amountStyle: "SPLIT",
      columns: { ...signed.columns, amount: "", debit: "Out", credit: "In", payee: "Name" },
    };
    const mapping = buildCsvMapping(split, "USD");
    expect(mapping).toMatchObject({
      delimiter: ";",
      amount_mode: "SPLIT",
      columns: {
        booking_date: "Date",
        debit: "Out",
        credit: "In",
        description: "Memo",
        payee: "Name",
      },
      currency_default: "USD",
    });
    expect(mapping).not.toHaveProperty("sign_rule");
    expect((mapping.columns as Record<string, string>).amount).toBeUndefined();
  });

  it("says what is still missing", () => {
    expect(csvSetupProblem(defaultCsvSetup())).toBe("Choose the date column.");
    expect(csvSetupProblem({ ...signed, columns: { ...signed.columns, amount: "" } })).toBe(
      "Choose the amount column.",
    );
    expect(csvSetupProblem(signed)).toBeNull();
    expect(
      csvSetupProblem({
        ...signed,
        amountStyle: "SPLIT",
        columns: { ...signed.columns, debit: "X", credit: "X" },
      }),
    ).toBe("Debit and credit need two different columns.");
  });
});

describe("review", () => {
  const row = (over: Partial<StagedRow>): StagedRow => ({
    row_index: 0,
    status: "PARSED",
    booking_date: "2026-01-01",
    amount: "10.0000",
    currency: "INR",
    direction: "DEBIT",
    description: null,
    reference: null,
    payee: null,
    parse_error: null,
    ...over,
  });

  it("counts parsed, malformed and duplicate rows", () => {
    const rows = [
      row({ row_index: 0 }),
      row({ row_index: 1 }),
      row({ row_index: 2, status: "MALFORMED", parse_error: "bad date" }),
      row({ row_index: 3, status: "DUPLICATE" }),
    ];
    expect(reviewCounts({ rows, truncated: false }, null)).toEqual({
      parsed: 2,
      malformed: 1,
      duplicate: 1,
    });
  });

  it("trusts the parse totals when the list was cut short", () => {
    const counts = reviewCounts(
      { rows: [row({ row_index: 0 })], truncated: true },
      { importId: "i", parsed: 5000, malformed: 12 },
    );
    expect(counts).toEqual({ parsed: 5000, malformed: 12, duplicate: 0 });
  });

  it("puts every row state in words", () => {
    expect(rowStateText(row({}))).toBe("Ready to commit");
    expect(rowStateText(row({ status: "MALFORMED", parse_error: "bad date" }))).toBe(
      "Skipped: bad date",
    );
    expect(rowStateText(row({ status: "MALFORMED" }))).toBe("Skipped: could not be read");
    expect(rowStateText(row({ status: "DUPLICATE" }))).toBe("Skipped: already imported");
  });
});

describe("appendNewlines", () => {
  it("only appends trailing newlines and never changes the data bytes", () => {
    const data = new TextEncoder().encode("a,b\n1,2");
    expect(appendNewlines(data, 0)).toBe(data);
    const out = appendNewlines(data, 3);
    expect(Array.from(out.slice(0, data.length))).toEqual(Array.from(data));
    expect(Array.from(out.slice(data.length))).toEqual([10, 10, 10]);
  });

  it("allows twenty column changes per file", () => {
    expect(MAX_COLUMN_CHANGES).toBe(20);
  });

  it("moves a file across the inline limit when the newlines tip it over", () => {
    expect(stagePath(INLINE_LIMIT_BYTES)).toBe("inline");
    expect(stagePath(INLINE_LIMIT_BYTES + 1)).toBe("evidence");
  });
});
