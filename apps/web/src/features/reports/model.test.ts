import { describe, expect, it } from "vitest";

import type { AgingPage, StatementPage } from "./api";
import { agingTable, mergeStatementPages, statementTable, UNKNOWN_PARTY } from "./model";

const aging: AgingPage = {
  as_of: "2026-11-18",
  bucket_labels: ["CURRENT", "1-30", "31-60", "61-90", "91+"],
  rows: [
    {
      open_item_id: "oi-1",
      party_id: "p-1",
      document_number: "INV-001",
      book_id: "b",
      currency: "AUD",
      original_amount: "1000.0000",
      allocated_as_of: "0.0000",
      residual_as_of: "1000.0000",
      due_date: "2026-11-30",
      days_overdue: 0,
      bucket: "CURRENT",
    },
    {
      open_item_id: "oi-2",
      party_id: "p-missing",
      document_number: "INV-002",
      book_id: "b",
      currency: "AUD",
      original_amount: "250.5000",
      allocated_as_of: "0.0000",
      residual_as_of: "250.5000",
      due_date: "2026-08-01",
      days_overdue: 109,
      bucket: "91+",
    },
  ],
  totals: [
    {
      currency: "AUD",
      item_count: 2,
      bucket_totals: ["1000.0000", "0.0000", "0.0000", "0.0000", "250.5000"],
      total: "1250.5000",
    },
  ],
  page: { count: 2, has_more: false, next_cursor: null },
};

describe("agingTable", () => {
  it("puts each remaining amount in its bucket column and keeps the server totals", () => {
    const table = agingTable([aging], new Map([["p-1", "Acme Pty Ltd"]]))!;
    expect(table.columns.map((c) => c.label)).toEqual([
      "Party",
      "Document",
      "Due date",
      "Currency",
      "Current",
      "1-30",
      "31-60",
      "61-90",
      "91+",
    ]);
    expect(table.rows[0]!.cells).toEqual([
      "Acme Pty Ltd",
      "INV-001",
      "30 Nov 2026",
      "AUD",
      "1000.0000",
      "",
      "",
      "",
      "",
    ]);
    expect(table.rows[1]!.cells.slice(0, 2)).toEqual([UNKNOWN_PARTY, "INV-002"]);
    expect(table.rows[1]!.cells[8]).toBe("250.5000");
    expect(table.rows[2]).toEqual({
      kind: "total",
      cells: ["Total", "2 items", "", "AUD", "1000.0000", "0.0000", "0.0000", "0.0000", "250.5000"],
    });
  });

  it("is empty when nothing is outstanding", () => {
    expect(agingTable([{ ...aging, rows: [] }], new Map())).toBeNull();
  });
});

const line = (date: string, amount: string, kind = "DOCUMENT_ISSUED") => ({
  accounting_date: date,
  kind,
  amount,
  currency: "AUD",
  reference: "INV-1",
});

const page = (
  lines: ReturnType<typeof line>[],
  next: string | null,
  currency = "AUD",
): StatementPage => ({
  party_id: "p-1",
  from: "2026-11-01",
  to: "2026-11-30",
  statements: [
    {
      book_id: "b",
      currency,
      opening_balance: "100.0000",
      closing_balance: "450.2500",
      line_count: 3,
      lines,
      has_more: next !== null,
    },
  ],
  page: { has_more: next !== null, next_cursor: next },
});

describe("statementTable", () => {
  it("joins later pages onto the same currency and keeps balances as returned", () => {
    const pages = [
      page(
        [line("2026-11-02", "300.2500"), line("2026-11-05", "-50.0000", "SETTLEMENT_DECLARED")],
        "c1",
      ),
      page([line("2026-11-20", "100.0000")], null),
    ];
    expect(mergeStatementPages(pages)).toHaveLength(1);
    const table = statementTable(pages)!;
    expect(table.rows.map((r) => r.cells.slice(1))).toEqual([
      ["1 Nov 2026", "Opening balance", "", "100.0000"],
      ["2 Nov 2026", "Document issued", "INV-1", "300.2500"],
      ["5 Nov 2026", "Payment or credit declared", "INV-1", "-50.0000"],
      ["20 Nov 2026", "Document issued", "INV-1", "100.0000"],
      ["30 Nov 2026", "Closing balance", "", "450.2500"],
    ]);
  });

  it("is empty when the server returns no statements", () => {
    expect(statementTable([{ ...page([], null), statements: [] }])).toBeNull();
  });
});
