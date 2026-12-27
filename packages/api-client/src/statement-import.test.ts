import { describe, expect, it } from "vitest";
import {
  checkStatementBalance,
  parseStatement,
  reconcileStatement,
  xlsxStatementTables,
  type StatementDocument,
} from "./statement-import";

const options = {
  format: "CSV" as const,
  source_ref: "media:fixture",
  currency: "INR",
  date_order: "DMY" as const,
};
const statement =
  "Date,Description,Debit,Credit,Reference\n02/10/2026,Example Software,118.02,,INV1001\n03/10/2026,Customer transfer,,250.0001,SALE1001";
const invoice: StatementDocument = {
  source_ref: "media:invoice",
  invoice_number: "INV1001",
  document_date: "2026-10-02",
  counterparty: "Example Software",
  kind: "PURCHASE",
  currency: "INR",
  taxable_amount: "100.0200",
  cgst: "0.0000",
  sgst: "0.0000",
  igst: "18.0000",
  cess: "0.0000",
};

describe("statement normalization", () => {
  it("normalizes quoted CSV, Indian grouping, multiline text and four-decimal large values exactly", () => {
    const result = parseStatement(
      'Date,Description,Debit,Credit\r\n02/10/2026,"Example, Software\nsubscription","1,23,456.1234",\r\n03/10/2026,Refund,,999999999999999999.1234',
      options,
    );
    expect(result.lines.map((line) => line.amount)).toEqual([
      "123456.1234",
      "999999999999999999.1234",
    ]);
    expect(result.lines[0]?.description).toBe(
      "Example, Software\nsubscription",
    );
    expect(result.lines[0]).toMatchObject({
      source_ref: "media:fixture",
      source_line: 2,
      date: "2026-10-02",
      direction: "DEBIT",
      reviewed: false,
      business_purpose: "UNCONFIRMED",
    });
  });
  it("never guesses date or signed-amount conventions", () => {
    const text = "Date,Description,Amount\n02/10/2026,Merchant,-118.0200";
    expect(
      parseStatement(text, { ...options, date_order: undefined }).lines,
    ).toHaveLength(0);
    expect(parseStatement(text, options).issues.join(" ")).toContain(
      "negative amounts",
    );
    expect(
      parseStatement(text, { ...options, amount_sign: "DEBITS_NEGATIVE" })
        .lines[0]?.direction,
    ).toBe("DEBIT");
    expect(
      parseStatement(text, { ...options, amount_sign: "CREDITS_NEGATIVE" })
        .lines[0]?.direction,
    ).toBe("CREDIT");
  });
  it("recognizes common bank headings while preserving the printed calendar date", () => {
    const parsed = parseStatement(
      "Date,Narration,Chq./Ref.No.,Value Dt,Withdrawal Amt.,Deposit Amt.,Closing Balance\n02/10/2026 18:30:00,Example Software,TXN1,03/10/2026,118.02,,881.98",
      options,
    );
    expect(parsed.lines[0]).toMatchObject({
      date: "2026-10-02",
      reference: "TXN1",
      direction: "DEBIT",
      amount: "118.0200",
    });
  });
  it("rejects conflicting directions/currencies, invalid dates, float precision, and dual amounts", () => {
    for (const [date, debit, credit] of [
      ["31/02/2026", "10", ""],
      ["01/10/2026", "1.00001", ""],
      ["01/10/2026", "10", "10"],
      ["01/10/2026", "10 CR", ""],
      ["01/10/2026", "USD 10", ""],
      ["01/10/2026", "1e2", ""],
    ]) {
      const result = parseStatement(
        `Date,Description,Debit,Credit\n${date},Merchant,${debit},${credit}`,
        options,
      );
      expect(result.lines).toHaveLength(0);
      expect(result.partial).toBe(true);
      expect(result.issues).toHaveLength(2);
    }
  });
  it("rejects invalid CSV structure and duplicate headers", () => {
    for (const text of [
      'Date,Description,Debit\n2026-10-01,"unterminated,10',
      "Date,Description,Debit,Debit\n2026-10-01,x,10,10",
    ])
      expect(() => parseStatement(text, options)).toThrow();
    expect(
      parseStatement("Date,Description,Debit\n2026-10-01,x,10,extra", options)
        .lines,
    ).toHaveLength(0);
  });
  it("handles OFX 1 SGML and OFX 2 XML without evaluating XML entities", () => {
    for (const closing of [false, true]) {
      const tags = (name: string, value: string) =>
        `<${name}>${value}${closing ? `</${name}>` : "\n"}`;
      const text = `<OFX>${tags("CURDEF", "INR")}<BANKTRANLIST><STMTTRN>${tags("DTPOSTED", "20261002120000.000[5.5:IST]")}${tags("TRNAMT", "-118.0200")}${tags("FITID", "TXN1")}${tags("NAME", "Example &amp; Software")}</STMTTRN></BANKTRANLIST></OFX>`;
      expect(
        parseStatement(text, { ...options, format: "OFX" }).lines[0],
      ).toMatchObject({
        date: "2026-10-02",
        amount: "118.0200",
        direction: "DEBIT",
        provider_id: "TXN1",
        description: "Example & Software",
      });
    }
    expect(() =>
      parseStatement(
        '<!DOCTYPE OFX [<!ENTITY x SYSTEM "file:///private">]><OFX/>',
        { ...options, format: "OFX" },
      ),
    ).toThrow();
  });
  it("reads each escaped character in an OFX name once", () => {
    const text =
      "<OFX><CURDEF>INR<BANKTRANLIST><STMTTRN><DTPOSTED>20261002<TRNAMT>-10<FITID>T1<NAME>A &amp;lt;b&amp;gt; &lt;c&gt;</STMTTRN></BANKTRANLIST></OFX>";
    expect(
      parseStatement(text, { ...options, format: "OFX" }).lines[0]!.description,
    ).toBe("A &lt;b&gt; <c>");
  });
  it("flags duplicate provider identities and refuses mixed account/currency OFX", () => {
    const txn = "<STMTTRN><DTPOSTED>20261002<TRNAMT>-10<FITID>SAME</STMTTRN>";
    const result = parseStatement(
      `<CURDEF>INR<BANKTRANLIST>${txn}${txn}</BANKTRANLIST>`,
      { ...options, format: "OFX" },
    );
    expect(result.lines[1]?.issues.join()).toContain("Duplicate");
    expect(() =>
      checkStatementBalance(result.lines, "100", "80", "INR"),
    ).toThrow();
    expect(() =>
      parseStatement(`<CURDEF>INR<CURDEF>USD${txn}`, {
        ...options,
        format: "OFX",
      }),
    ).toThrow();
    expect(() =>
      parseStatement(`<CURDEF>INR<ACCTID>1<ACCTID>2${txn}`, {
        ...options,
        format: "OFX",
      }),
    ).toThrow();
  });
  it("parses one explicit card alert as partial evidence and rejects ambiguous amounts", () => {
    const result = parseStatement(
      "You spent USD 12.8800 at Example Hosting on 28-Oct-2026. Ref TXN1234.",
      { ...options, format: "TEXT", currency: undefined },
    );
    expect(result.partial).toBe(true);
    expect(result.lines[0]).toMatchObject({
      amount: "12.8800",
      currency: "USD",
      description: "Example Hosting",
      reference: "TXN1234",
      direction: "DEBIT",
    });
    expect(() =>
      parseStatement(
        "You spent INR 10 on 2026-10-02. Available balance INR 90.",
        { ...options, format: "TEXT" },
      ),
    ).toThrow();
    const hold = parseStatement(
      "Card validation charged USD 1.00 at Example on 2026-10-02.",
      { ...options, format: "TEXT", currency: "USD" },
    );
    expect(hold.lines[0]?.issues.join()).toContain("hold");
  });
  it("checks exact balance arithmetic without inferring coverage or tax", () => {
    const lines = parseStatement(statement, options).lines;
    expect(
      checkStatementBalance(lines, "1000.0000", "1131.9801", "INR"),
    ).toMatchObject({
      balanced: true,
      calculated_closing: "1131.9801",
      difference: "0.0000",
    });
    expect(
      checkStatementBalance(lines, "1000", "1131.98", "INR").difference,
    ).toBe("0.0001");
  });
});
describe("evidence-backed proposals", () => {
  it("uses amount, currency, direction, date and reference/merchant together", () => {
    const lines = parseStatement(statement, options).lines;
    const [match] = reconcileStatement(lines, [invoice]);
    expect(match).toMatchObject({
      status: "CANDIDATE",
      confirmed: false,
      candidates: [{ source_ref: "media:invoice", invoice_number: "INV1001" }],
    });
    expect(match?.candidates[0]?.evidence).toContain(
      "Invoice reference appears in payment evidence",
    );
    for (const patch of [
      { currency: "USD" },
      { document_date: "2026-08-01" },
      { kind: "SALE" as const },
      { taxable_amount: "100.0201" },
      { counterparty: "Unrelated Supplier", invoice_number: "OTHER" },
      { excluded: true },
    ])
      expect(
        reconcileStatement(lines, [{ ...invoice, ...patch }])[0]?.status,
      ).toBe("UNMATCHED");
  });
  it("surfaces ambiguity and never confirms matching or input credit", () => {
    const lines = parseStatement(statement, options).lines;
    expect(
      reconcileStatement(lines, [
        invoice,
        { ...invoice, source_ref: "media:second" },
      ])[0],
    ).toMatchObject({ status: "AMBIGUOUS", confirmed: false });
    const malformed = { ...invoice, taxable_amount: "1.00001" };
    expect(reconcileStatement(lines, [malformed])[0]?.status).toBe("UNMATCHED");
  });
});

describe("lexical spreadsheet tables", () => {
  it("retains sparse source rows and skips formula values instead of trusting caches", () => {
    const text =
      "[Sheet: Card]\nA1\tDate\nB1\tDescription\nC1\tDebit\nD1\tCredit\nA7\t2026-10-02\nB7\tExample Software\nC7\t118.0200\nA9\t2026-10-03\nB9\tFormula row\nC9\t[formula: SUM(C1:C8); unverified cached value]\t999\n[Sheet: Savings]\nA1\tDate\nB1\tDescription\nC1\tAmount\nA2\t2026-10-04\nB2\tOther\nC2\t-20";
    const tables = xlsxStatementTables(text);
    expect(tables.map((table) => table.name)).toEqual(["Card", "Savings"]);
    const parsed = parseStatement(tables[0]!.csv, {
      ...options,
      source_ref: "media:fixture#sheet=Card",
    });
    expect(parsed.lines).toHaveLength(1);
    expect(parsed.lines[0]).toMatchObject({
      source_line: 7,
      amount: "118.0200",
      id: "media:fixture#sheet=Card#row=7",
    });
    expect(tables[0]?.issues.join()).toContain("row 9");
    expect(() => xlsxStatementTables("[Sheet: X]\nAAAA1\tToo wide")).toThrow();
  });
  it("requires explicit Excel date epoch, rejects Excel's fictitious day, and supports known serial dates", () => {
    const csv = "Date,Description,Debit\n46297,Merchant,10";
    expect(parseStatement(csv, options).lines).toHaveLength(0);
    expect(
      parseStatement(csv, { ...options, date_order: "EXCEL_1900" }).lines[0]
        ?.date,
    ).toBe("2026-10-02");
    expect(
      parseStatement("Date,Description,Debit\n60,Merchant,10", {
        ...options,
        date_order: "EXCEL_1900",
      }).lines,
    ).toHaveLength(0);
    expect(
      parseStatement("Date,Description,Debit\n0,Merchant,10", {
        ...options,
        date_order: "EXCEL_1904",
      }).lines[0]?.date,
    ).toBe("1904-01-01");
  });
});
