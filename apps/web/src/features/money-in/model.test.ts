import { describe, expect, it } from "vitest";

import {
  receiptErrors,
  hasInvoiceErrors,
  hasReceiptErrors,
  invoiceErrors,
  documentRef,
  documentStatusBadge,
  draftTotalsAvailable,
  headerGrossOrNull,
  invoiceScreenState,
  isPartPaid,
  isZeroMoney,
  openItemBadge,
} from "./model";
import type { DocumentHeader, OpenItem } from "./api";

function header(partial: Partial<DocumentHeader>): DocumentHeader {
  return {
    status: "DRAFT",
    temporary_ref: "TMP-1",
    document_number: null,
    gross_total: "0.0000",
    ...partial,
  } as DocumentHeader;
}

function item(partial: Partial<OpenItem>): OpenItem {
  return {
    lifecycle: "OPEN",
    dispute_state: "NONE",
    allocated_total: "0.0000",
    open_amount: "100.0000",
    original_amount: "100.0000",
    ...partial,
  } as OpenItem;
}

describe("documentStatusBadge / openItemBadge", () => {
  it("maps document status", () => {
    expect(documentStatusBadge(header({ status: "DRAFT" }))).toEqual({
      label: "Draft",
      tone: "neutral",
    });
    expect(documentStatusBadge(header({ status: "ISSUED" }))).toEqual({
      label: "Issued",
      tone: "accent",
    });
    expect(documentStatusBadge(header({ status: "WEIRD" }))).toEqual({
      label: "WEIRD",
      tone: "neutral",
    });
  });

  it("maps open item lifecycle incl. part-paid + dispute", () => {
    expect(openItemBadge(item({}))).toEqual({ label: "Open", tone: "accent" });
    expect(openItemBadge(item({ allocated_total: "40.0000", open_amount: "60.0000" }))).toEqual({
      label: "Part paid",
      tone: "warning",
    });
    expect(openItemBadge(item({ lifecycle: "SETTLED", open_amount: "0.0000" }))).toEqual({
      label: "Paid",
      tone: "success",
    });
    expect(openItemBadge(item({ dispute_state: "DISPUTED" }))).toEqual({
      label: "Disputed",
      tone: "warning",
    });
  });
});

describe("isPartPaid / isZeroMoney", () => {
  it("detects part-paid without arithmetic", () => {
    expect(isPartPaid(item({ allocated_total: "40.0000" }))).toBe(true);
    expect(isPartPaid(item({ allocated_total: "0.0000" }))).toBe(false);
    expect(
      isPartPaid(item({ lifecycle: "SETTLED", allocated_total: "40.0000", open_amount: "0.0000" })),
    ).toBe(false);
  });

  it("recognizes zero money strings", () => {
    expect(isZeroMoney("0.0000")).toBe(true);
    expect(isZeroMoney("-0.0000")).toBe(true);
    expect(isZeroMoney("0.01")).toBe(false);
    expect(isZeroMoney(null)).toBe(false);
  });
});

describe("invoiceScreenState", () => {
  it("draft stays draft", () => {
    expect(invoiceScreenState(header({}), item({}))).toBe("draft");
    expect(invoiceScreenState(header({}), null)).toBe("draft");
  });
  it("issued + fully open item → issued-unpaid", () => {
    expect(invoiceScreenState(header({ status: "ISSUED" }), item({}))).toBe("issued-unpaid");
  });
  it("issued + partial allocation → part-paid", () => {
    expect(
      invoiceScreenState(
        header({ status: "ISSUED" }),
        item({ allocated_total: "10.0000", open_amount: "90.0000" }),
      ),
    ).toBe("part-paid");
  });
  it("issued + settled item → paid", () => {
    expect(
      invoiceScreenState(
        header({ status: "ISSUED" }),
        item({ lifecycle: "SETTLED", open_amount: "0.0000", allocated_total: "100.0000" }),
      ),
    ).toBe("paid");
  });
  it("voided wins over item state", () => {
    expect(invoiceScreenState(header({ status: "VOIDED" }), item({}))).toBe("voided");
  });
});

describe("totals helpers", () => {
  it("headerGrossOrNull hides the draft zero placeholder", () => {
    expect(headerGrossOrNull(header({ gross_total: "0.0000" }))).toBeNull();
    expect(headerGrossOrNull(header({ gross_total: "94400.0000" }))).toBe("94400.0000");
  });
  it("draftTotalsAvailable is false for the zero-total draft", () => {
    expect(draftTotalsAvailable(header({}))).toBe(false);
    expect(draftTotalsAvailable(header({ status: "ISSUED" }))).toBe(true);
  });
});

describe("documentRef", () => {
  it("prefers document_number, falls back to temporary_ref", () => {
    expect(documentRef(header({ document_number: "INV-1042" }))).toBe("INV-1042");
    expect(documentRef(header({}))).toBe("TMP-1");
  });
});

describe("invoiceErrors", () => {
  const good = {
    party_id: "p1",
    currency: "INR",
    lines: [{ description: "Design", quantity: "1", unit_price: "99999999999999999999.1234" }],
  };
  it("passes a complete form", () => {
    expect(hasInvoiceErrors(invoiceErrors(good))).toBe(false);
  });
  it("names each field that is missing", () => {
    expect(
      invoiceErrors({
        party_id: null,
        currency: " ",
        lines: [good.lines[0]!, { description: " ", quantity: "", unit_price: "" }],
      }),
    ).toEqual({
      customer: "Choose a customer.",
      currency: "A currency is required.",
      lines: [
        {},
        {
          description: "Enter a description.",
          quantity: "Enter a quantity.",
          unit_price: "Enter a unit price.",
        },
      ],
    });
  });
  it("refuses text the server would refuse as a number", () => {
    const price = (unit_price: string) =>
      invoiceErrors({ ...good, lines: [{ ...good.lines[0]!, unit_price }] }).lines[0]!.unit_price;
    expect(price("1,000")).toMatch(/such as/);
    expect(price("1e3")).toMatch(/such as/);
    expect(price("-25.50")).toBeUndefined();
  });
});

describe("receiptErrors", () => {
  const good = {
    open_item_id: "oi1",
    amount: "40000.0000",
    source_ref: "REC-040",
    funding_account_id: "a1",
    accounting_date: "2026-10-06",
  };
  const said = (over: Partial<Parameters<typeof receiptErrors>[0]>) =>
    receiptErrors({ ...good, ...over });
  it("passes a complete receipt", () => {
    expect(hasReceiptErrors(said({}))).toBe(false);
  });
  it("names each field that is missing or misshapen", () => {
    expect(said({ open_item_id: null }).invoice).toMatch(/invoice/);
    expect(said({ amount: "" }).amount).toMatch(/Enter the amount/);
    expect(said({ amount: "abc" }).amount).toMatch(/such as/);
    expect(said({ amount: "1.23456" }).amount).toMatch(/such as/);
    expect(said({ amount: "0.0000" }).amount).toMatch(/above zero/);
    expect(said({ source_ref: "" }).reference).toMatch(/reference/);
    expect(said({ funding_account_id: null }).account).toMatch(/account/);
    expect(said({ accounting_date: "" }).date).toMatch(/date/);
  });
});
