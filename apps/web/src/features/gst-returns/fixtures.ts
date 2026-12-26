//! Answers of the GST return reads for tests and previews. Not shipped: only
//! those import it.

import type {
  GstCalendar,
  GstCalendarReturn,
  GstHeads,
  GstPreparedReturn,
  GstReturnRef,
  GstSettlement,
  Gstr2bReconciliation,
  Gstr2bRow,
} from "@finops/api-client";

export const heads = (igst = "0.0000", cgst = "0.0000", sgst = cgst): GstHeads => ({
  igst,
  cgst,
  sgst,
});

export const calendarReturn = (over: Partial<GstCalendarReturn> = {}): GstCalendarReturn => ({
  form: "GSTR1",
  period: "2026-11",
  period_start: "2026-11",
  period_months: 1,
  starts_on: "2026-11-01",
  ends_on: "2026-11-30",
  due_on: "2026-12-11",
  status: "OVERDUE",
  reason: null,
  latest_version: null,
  filing: null,
  settlement: null,
  ...over,
});

export const calendar = (returns: GstCalendarReturn[], more: string[] = []): GstCalendar => ({
  today: "2026-12-25",
  registrations: ["27AAACM5586C1Z6", ...more].map((gstin, index) => ({
    registration_id: `reg-${index + 1}`,
    gstin,
    preferences: {
      version: 0,
      frequency: "MONTHLY",
      effective_from: null,
      is_default: true,
    },
    returns,
  })),
});

export const NOVEMBER: GstReturnRef = {
  registration_id: "reg-1",
  form: "GSTR3B",
  period_start: "2026-11",
  period_months: 1,
};

export const prepared = (over: Partial<GstPreparedReturn> = {}): GstPreparedReturn => ({
  registration_id: "reg-1",
  gstin: "27AAACM5586C1Z6",
  form: "GSTR3B",
  period: "2026-11",
  period_start: "2026-11",
  period_months: 1,
  sections: [],
  table_3b: [
    {
      code: "3.1(a)",
      label: "Taxable sales",
      records: 12,
      taxable: "9876543210.5000",
      tax: heads("1800.0000", "88888.8888"),
    },
  ],
  hsn: [],
  series: [],
  document_count: 1,
  documents: [
    {
      header_id: "h-1",
      kind: "INVOICE",
      number: "INV-1042",
      date: "2026-11-04",
      party: "Orbit Traders",
      gstin: "27AAACO1234A1Z5",
      supply_type: "INTRA",
      reverse_charge: false,
      invoice_value: "116543.8780",
      records: [],
    },
  ],
  exceptions: [],
  exception_counts: { blocking: 0, warnings: 0 },
  version: {
    version: 2,
    payload_digest: "a1b2c3d4e5f6".padEnd(64, "0"),
    books_fingerprint: "f".repeat(64),
    builder_version: 6,
    pack_version: "2026.4.0",
    preparer_kind: "PERSON",
    automation_id: null,
    policy: null,
    prepared_by: "u1",
    prepared_at: "2026-12-03T06:00:00Z",
  },
  nil: false,
  tie_out: {
    holds: true,
    sides: [
      {
        side: "OUTPUT",
        ledger: heads("1800.0000", "88888.8888"),
        reported: heads("1800.0000", "88888.8888"),
        named_items: heads(),
      },
    ],
    items: [],
  },
  credit: {
    import_of_services: heads(),
    reverse_charge: heads(),
    other: heads("0.0000", "1000.2500"),
    notes: heads(),
    blocked: heads(),
    reversed: heads(),
  },
  interstate: [],
  liability: {
    output_tax: heads("1800.0000", "88888.8888"),
    reverse_charge: heads(),
    opening_credit: heads(),
    opening_source: "UNKNOWN",
    net_credit: heads("0.0000", "1000.2500"),
    credit_available: heads("0.0000", "1000.2500"),
    set_off: {
      from_igst: heads(),
      from_cgst: heads("0.0000", "1000.2500", "0.0000"),
      from_sgst: heads("0.0000", "0.0000", "1000.2500"),
    },
    cash: heads("1800.0000", "87888.6388"),
    closing_credit: heads(),
  },
  reconciliation_counts: {},
  conditions: {
    period_ended: true,
    due_on: "2026-12-20",
    due_date_passed: true,
    stale: false,
    latest: true,
  },
  filing: null,
  corrections: [],
  settlement: null,
  settlements: [],
  review: {
    version: 3,
    decisions: {
      sales_complete: true,
      purchases_complete: true,
      outward_treatments: {},
      claim_no_credit: false,
      supplier_refs: {},
      note_links: {},
      reverse_charge_credit: {},
      voids_acknowledged: {},
      rounding_accepted: {},
    },
  },
  rounding: { count: 0, difference: "0.0000", digest: "d".repeat(64), accepted: false, rows: [] },
  file_refusals: [],
  ready_to_export: true,
  not_ready: [],
  filing_available: false,
  ready_to_file: false,
  ...over,
});

export const FILING: NonNullable<GstPreparedReturn["filing"]> = {
  version: 2,
  payload_digest: "a1b2c3d4e5f6".padEnd(64, "0"),
  arn: "AA271126000001A",
  filed_on: "2026-12-18",
  evidence_ids: ["ev-1"],
  gstr1_filed_elsewhere: false,
  notes: "",
  filed_by: "u1",
  recorded_at: "2026-12-18T06:00:00Z",
};

export const settlement = (over: Partial<GstSettlement> = {}): GstSettlement => ({
  settlement_id: "s-1",
  kind: "SETTLEMENT",
  reverses_settlement_id: null,
  live: true,
  payment_date: "2026-12-18",
  cash_account_id: "a-1",
  challans: [],
  evidence_ids: ["ev-2"],
  amounts: {
    output_tax: heads("1800.0000", "88888.8888"),
    reverse_charge: heads(),
    set_off: { from_igst: heads(), from_cgst: heads(), from_sgst: heads() },
    cash_computed: heads("1800.0000", "87888.6388"),
    cash_paid: heads("1800.0000", "87889.0000"),
    interest: heads(),
    late_fee: heads(),
    closing_carry: heads(),
  },
  difference: heads("0.0000", "0.3612"),
  difference_reason: "The portal takes whole rupees.",
  input_role_fallback: false,
  journal_id: "j-1",
  recorded_at: "2026-12-18T06:00:00Z",
  ...over,
});

export const row = (over: Partial<Gstr2bRow> = {}): Gstr2bRow => ({
  outcome: "MATCHED",
  header_id: "b-1",
  book_number: "BILL-104",
  gstin: "27AAACD1234A1Z5",
  supplier: "Dune Logistics",
  reference: { number: "DL/104", date: "2026-11-04" },
  kind: "INVOICE",
  books: heads("0.0000", "90.0000"),
  statement: heads("0.0000", "90.0000"),
  claimed: heads(),
  ...over,
});

export const statement = (
  rows: Gstr2bRow[],
  over: Partial<Gstr2bReconciliation> = {},
): Gstr2bReconciliation => ({
  registration_id: "reg-1",
  gstin: "27AAACM5586C1Z6",
  month: "2026-11",
  period: "2026-11",
  period_start: "2026-11",
  period_months: 1,
  statement: {
    version: 1,
    evidence_id: "ev-9",
    raw_sha256: "a".repeat(64),
    imported_at: "2026-12-14T06:00:00Z",
    rows: 41,
    complete: true,
    unsupported_tables: [],
  },
  compared_with: "books",
  counts: rows.reduce<Gstr2bReconciliation["counts"]>(
    (counts, entry) => ({ ...counts, [entry.outcome]: (counts[entry.outcome] ?? 0) + 1 }),
    {},
  ),
  row_count: rows.length,
  rows,
  credit: null,
  ...over,
});
