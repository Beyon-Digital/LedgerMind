//! A document as the server sends it. Amounts are printed text. Not shipped.

import type { DocumentView, PublicDocument, StatementView } from "@finops/api-client";

export const TOKEN = "tok_abc-123";

const seller = {
  name: "Aster Studio",
  legal_name: "Aster Design Private Limited",
  address_lines: ["12 Lake Road", "Pune 411001"],
  tax_id_label: "GSTIN",
  tax_id: "27ABCDE1234F1Z5",
  phone: "+91 98765 43210",
  email: "accounts@aster.example",
};
const buyer = {
  name: "Orbit Traders",
  legal_name: null,
  address_lines: ["4 Mill Street", "Nashik 422001"],
  tax_id_label: "GSTIN",
  tax_id: "27PQRSX5678L1Z2",
  phone: null,
  email: null,
};

export const BANK = {
  account_name: "Aster Design Pvt Ltd",
  account_number: "001234567890",
  bank_name: "Example Bank",
  branch: "Pune",
  routing_label: "IFSC",
  routing_code: "EXMP0001234",
};

export const UPI = "upi://pay?pa=aster@okexample&pn=Aster%20Studio&am=117705.01&cu=INR&tn=INV-7";

export const invoice = (over: Partial<DocumentView> = {}): DocumentView => ({
  kind: "INVOICE",
  title: "Tax invoice",
  number: "INV-7",
  issue_date: "2026-12-01",
  due_date: "2026-12-31",
  currency: "INR",
  seller,
  buyer,
  place_of_supply: "Maharashtra (27)",
  original: null,
  reason: null,
  lines: [
    {
      description: "Brand identity design",
      hsn_sac: "998391",
      quantity: "1",
      unit: null,
      unit_price: "99,750.00",
      discount: null,
      tax_rate: "18%",
      amount: "99,750.00",
    },
    {
      description: "Printed stationery",
      hsn_sac: "4820",
      quantity: "2.5",
      unit: "box",
      unit_price: "20.00",
      discount: "50.00",
      tax_rate: "18%",
      amount: "0.00",
    },
  ],
  prices_include_tax: false,
  subtotal: "99,750.00",
  taxes: [
    { label: "CGST 9%", amount: "8,977.50" },
    { label: "SGST 9%", amount: "8,977.50" },
  ],
  rounding: "0.01",
  total: "1,17,705.01",
  exact_total: null,
  tax_payable_by_recipient: false,
  reverse_charge: [],
  tax_summary: [
    {
      hsn_sac: "998391",
      taxable: "99,750.00",
      taxes: [
        { label: "CGST 9%", amount: "8,977.50" },
        { label: "SGST 9%", amount: "8,977.50" },
      ],
    },
  ],
  memo: "Thank you for the quick sign-off.",
  footer_note: "Subject to Pune jurisdiction.",
  bank: null,
  upi_id: null,
  ...over,
});

export const statement = (): StatementView => ({
  kind: "STATEMENT",
  title: "Statement of account",
  from: "2026-10-01",
  to: "2026-12-31",
  seller,
  buyer,
  sections: [
    {
      currency: "INR",
      opening: "0.00",
      lines: [
        {
          date: "2026-12-01",
          detail: "Invoice",
          reference: "INV-7",
          amount: "1,17,705.01",
          balance: "1,17,705.01",
        },
        {
          date: "2026-12-20",
          detail: "Payment",
          reference: "",
          amount: "-17,705.01",
          balance: "1,00,000.00",
        },
      ],
      closing: "1,00,000.00",
      exact_closing: null,
    },
    { currency: "USD", opening: "40.00", lines: [], closing: "40.00", exact_closing: null },
  ],
  footer_note: null,
  bank: BANK,
  upi_id: "aster@okexample",
});

export const page = (over: Partial<PublicDocument> = {}): PublicDocument => ({
  document: invoice(),
  payment: {
    state: "OPEN",
    amount_due: "1,17,705.01",
    bank: BANK,
    upi_id: "aster@okexample",
    upi_payload: UPI,
  },
  logo: null,
  expires_at: "2027-03-01T00:00:00Z",
  reminders: "ON",
  ...over,
});
