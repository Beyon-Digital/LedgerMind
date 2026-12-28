import { describe, expect, it } from "vitest";

import {
  linkPayments,
  type BankPayment,
  type OpenDocument,
} from "./statement-links";

const paid = (over: Partial<BankPayment> = {}): BankPayment => ({
  bank_line_id: "l1",
  direction: "IN",
  amount: "1000.0000",
  currency: "INR",
  description: "NEFT/ORBIT LLP/609",
  payee: "Orbit Llp",
  ...over,
});
const doc = (over: Partial<OpenDocument> = {}): OpenDocument => ({
  open_item_id: "d1",
  side: "RECEIVABLE",
  document_number: "INV-0012",
  party_id: "p1",
  party_name: "Orbit LLP",
  currency: "INR",
  open_amount: "1000.0000",
  ...over,
});
const found = (payments: BankPayment[], documents: OpenDocument[]) =>
  [...linkPayments(payments, documents)].map(([line, link]) => [
    line,
    link.document.open_item_id,
    link.because,
  ]);

describe("linking a payment to its invoice or bill", () => {
  it("goes by the number, then the name, then the amount alone", () => {
    expect(found([paid({ description: "for inv 0012" })], [doc()])).toEqual([
      ["l1", "d1", "number"],
    ]);
    expect(found([paid()], [doc()])).toEqual([["l1", "d1", "name"]]);
    expect(found([paid({ payee: "X", description: "UPI" })], [doc()])).toEqual([
      ["l1", "d1", "amount"],
    ]);
  });

  it("never links money in to a bill, another currency or another amount", () => {
    expect(found([paid()], [doc({ side: "PAYABLE" })])).toEqual([]);
    expect(found([paid()], [doc({ currency: "USD" })])).toEqual([]);
    expect(found([paid()], [doc({ open_amount: "1000.0100" })])).toEqual([]);
  });

  it("links a part payment only when it names the invoice", () => {
    const part = paid({ amount: "400.0000" });
    expect(found([part], [doc()])).toEqual([]);
    expect(
      found([{ ...part, description: "part of INV-0012" }], [doc()]),
    ).toEqual([["l1", "d1", "number"]]);
  });

  it("does not choose between two that fit equally well", () => {
    expect(
      found(
        [paid()],
        [doc(), doc({ open_item_id: "d2", document_number: "INV-0013" })],
      ),
    ).toEqual([]);
    expect(found([paid(), paid({ bank_line_id: "l2" })], [doc()])).toEqual([]);
  });

  it("gives a document to the payment that names it", () => {
    expect(
      found(
        [paid(), paid({ bank_line_id: "l2", description: "INV0012 ORBIT" })],
        [doc()],
      ),
    ).toEqual([["l2", "d1", "number"]]);
  });

  it("does not take a common word for a name", () => {
    expect(
      found(
        [paid({ payee: "Blue Traders", description: "" })],
        [doc({ party_name: "Green Traders" })],
      ),
    ).toEqual([["l1", "d1", "amount"]]);
  });
});
