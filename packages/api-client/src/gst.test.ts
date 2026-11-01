import { describe, expect, it } from "vitest";
import { blankGstRecord, parseGstRecords } from "./gst";
const row = {
  ...blankGstRecord(),
  invoice_number: "INV1",
  counterparty: "Supplier",
  source_ref: "fixture:one",
  document_date: "2026-10-09",
  cgst: "0.0000",
  sgst: "0.0000",
  igst: "0.0000",
  cess: "0.0000",
  taxable_amount: "999999999999999999.1234",
  reviewed: true,
};
describe("GST document interchange", () => {
  it("preserves exact amounts and requires fresh review for imports", () => {
    const [record] = parseGstRecords(JSON.stringify({ records: [row] }));
    expect(record?.taxable_amount).toBe("999999999999999999.1234");
    expect(record?.reviewed).toBe(false);
  });
  it("rejects invalid calendar dates, float amounts and excessive precision", () => {
    for (const patch of [
      { document_date: "2026-02-30" },
      { taxable_amount: 10.1 },
      { cgst: "1.00001" },
      { taxable_amount: "-1" },
    ]) {
      expect(() =>
        parseGstRecords(JSON.stringify([{ ...row, ...patch }])),
      ).toThrow();
    }
  });
  it("does not turn arbitrary documents into valid GST rows", () => {
    expect(() =>
      parseGstRecords(JSON.stringify([{ invoice_number: "only" }])),
    ).toThrow();
    expect(() =>
      parseGstRecords(JSON.stringify(Array.from({ length: 101 }, () => row))),
    ).toThrow();
  });
});

it("retains foreign currency and reverse-charge flags without treating them as INR", () => {
  const [record] = parseGstRecords(
    JSON.stringify([{ ...row, currency: "USD", reverse_charge: true }]),
  );
  expect(record?.currency).toBe("USD");
  expect(record?.reverse_charge).toBe(true);
  expect(record?.reviewed).toBe(false);
});
