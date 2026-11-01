import { describe, it, expect } from "vitest";
import { exactJson, parseGstr2b, suggestGstFields } from "./gst-import";
describe("GST source imports", () => {
  it("keeps exact numeric lexemes beyond binary precision", () => {
    expect(
      exactJson('{"amount":9007199254740993.1250,"text":"42.00"}'),
    ).toEqual({ amount: "9007199254740993.1250", text: "42.00" });
  });
  it("never infers completeness from imported statement flags", () => {
    const v = parseGstr2b(
      JSON.stringify({
        period: "2026-10",
        gstin: "TEST",
        complete: true,
        records: [],
      }),
      "media:fixture",
    );
    expect(v.statement.complete).toBe(false);
  });
  it("imports the recognized B2B table with explicit omitted-table warning", () => {
    const v = parseGstr2b(
      '{"data":{"gstin":"TEST","rtnprd":"102026","docdata":{"b2b":[{"ctin":"SUPPLIER","inv":[{"inum":"A1","dt":"01-10-2026","txval":9007199254740993.1250,"igst":1.0001,"itcavl":"Y"}]}],"cdnr":[{"unsupported":"note"}]}}}',
      "media:fixture",
    );
    expect(v.statement.records[0]?.taxable_amount).toBe(
      "9007199254740993.1250",
    );
    expect(v.statement.records[0]?.document_date).toBe("2026-10-01");
    expect(v.warnings.length).toBeGreaterThan(1);
  });
  it("does not guess absent or ambiguous source amounts", () => {
    expect(
      suggestGstFields(
        "Invoice number: INV-42\nInvoice date: 2026-10-01\nTaxable value INR 1,000.00\nCGST 90.00\nSGST 90.00",
      ),
    ).toMatchObject({
      invoice_number: "INV-42",
      document_date: "2026-10-01",
      taxable_amount: "1000.00",
      cgst: "90.00",
      reviewed: false,
    });
    expect(suggestGstFields("IGST 18.00\nIGST 20.00").igst).toBeUndefined();
    expect(suggestGstFields("IGST -18.00").igst).toBeUndefined();
    expect(suggestGstFields("CGST 9.00%").cgst).toBeUndefined();
    expect(
      suggestGstFields("Taxable value 1,,000.00").taxable_amount,
    ).toBeUndefined();
  });
  it("requires taxable values instead of inventing missing zero amounts", () => {
    expect(() =>
      parseGstr2b(
        '{"period":"2026-10","gstin":"TEST","records":[{"kind":"PURCHASE"}]}',
        "media:fixture",
      ),
    ).toThrow(/taxable value/);
  });
});
