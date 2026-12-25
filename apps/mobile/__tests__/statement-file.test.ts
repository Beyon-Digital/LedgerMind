import {
  MAX_COLUMN_CHANGES,
  appendNewlines,
  buildCsvMapping,
  csvSetupProblem,
  defaultCsvSetup,
  detectDelimiter,
  firstLine,
  formatFromHead,
  formatFromName,
  columnValues,
  guessColumns,
  provenDateFormat,
  guessOfxVersion,
  parseHeaders,
  reviewCounts,
  rowStateText,
  splitCsvLine,
  type CsvSetup,
  type StagedRow,
} from "../src/lib/statement-file";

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
    expect(splitCsvLine('Date,"Paid, out",Amount', ",")).toEqual([
      "Date",
      "Paid, out",
      "Amount",
    ]);
    expect(parseHeaders("Date,,Amount,Date", ",")).toEqual(["Date", "Amount"]);
  });

  it("picks obvious columns and leaves the rest for the person", () => {
    const guessed = guessColumns([
      "Posting Date",
      "Narrative",
      "Amount",
      "Ref no",
      "Balance",
    ]);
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
    expect(guessed.columns).toMatchObject({
      date: "Date",
      debit: "Debit",
      credit: "Credit",
    });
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
      formatFromHead(
        '<Document xmlns="urn:iso:std:iso:20022:tech:xsd:camt.053.001.02">',
      ),
    ).toBe("CAMT053");
    expect(formatFromHead('<?xml version="1.0"?><?OFX OFXHEADER="200"?>')).toBe(
      "OFX",
    );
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
      columns: {
        ...signed.columns,
        amount: "",
        debit: "Out",
        credit: "In",
        payee: "Name",
      },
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
    expect(
      csvSetupProblem({
        ...signed,
        columns: { ...signed.columns, amount: "" },
      }),
    ).toBe("Choose the amount column.");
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
    expect(rowStateText(row({}))).toBe("Ready to import");
    expect(
      rowStateText(row({ status: "MALFORMED", parse_error: "bad date" })),
    ).toBe("Skipped: bad date");
    expect(rowStateText(row({ status: "MALFORMED" }))).toBe(
      "Skipped: could not be read",
    );
    expect(rowStateText(row({ status: "DUPLICATE" }))).toBe(
      "Skipped: already imported",
    );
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
});

describe("how a file's dates look", () => {
  it("is read when the values prove it, and asked when they do not", () => {
    expect(provenDateFormat(["01/02/2026", "20/12/2026"])).toBe("%d/%m/%Y");
    expect(provenDateFormat(["12/20/2026"])).toBe("%m/%d/%Y");
    expect(provenDateFormat(["2026-12-20", ""])).toBe("%Y-%m-%d");
    expect(provenDateFormat(["20-12-2026"])).toBe("%d-%m-%Y");
    // Either way round, so a person says.
    expect(provenDateFormat(["01/02/2026", "03/04/2026"])).toBe("");
    expect(provenDateFormat(["01-02-2026"])).toBe("");
    // Two styles in one file prove nothing, and neither does no date at all.
    expect(provenDateFormat(["20/12/2026", "12/20/2026"])).toBe("");
    expect(provenDateFormat(["Closing balance"])).toBe("");
  });

  it("comes from the date column only", () => {
    const file =
      '\uFEFFPosted,"Narration, full",Amount\r\n20/12/2026,"a,b",1\r\n';
    expect(columnValues(file, ",", "Posted")).toEqual(["20/12/2026"]);
    expect(columnValues(file, ",", "Narration, full")).toEqual(["a,b"]);
    expect(columnValues(file, ",", "Nope")).toEqual([]);
  });
});
