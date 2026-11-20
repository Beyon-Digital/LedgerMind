import { openRoute, recordRoute } from "../src/lib/surface-routes";

describe("where a record the server names opens", () => {
  it("maps every kind of record the server names to a native screen, or to none", () => {
    const open = (href_kind: string, id: string | null) =>
      openRoute({ href_kind, id });
    expect(open("bill", "b 1")).toBe("/money/bills/b%201");
    expect(open("bill", null)).toBe("/money/bills");
    expect(open("invoice", "h1")).toBe("/money/invoices/h1");
    expect(open("invoice", null)).toBe("/money/incoming");
    expect(open("party", "p1")).toBe("/purchases/vendors");
    expect(open("conversation", "c1")).toBe("/ask?conversation=c1");
    expect(open("conversation", null)).toBeNull();
    expect(open("payment_approval", "i1")).toBe("/payments/approve?intent=i1");
    expect(open("payment_approval", null)).toBe("/payments");
    expect(open("expense_claims", null)).toBe("/tools/expense");
    expect(open("procurement", null)).toBe("/procurement");
    expect(open("period_close", null)).toBe("/close");
    expect(open("journal", null)).toBe("/journal");
    expect(open("bank", null)).toBe("/banking");
    expect(open("bank_account", "a1")).toBe("/banking");
    expect(open("evidence", null)).toBe("/money/evidence");
    expect(open("work_item", "w1")).toBe("/audit");
    expect(open("something_new", "x")).toBeNull();
    expect(openRoute(null)).toBeNull();
  });

  it("opens the record an AI write produced, and nothing for a discarded draft", () => {
    expect(recordRoute({ kind: "journal", id: "j1" })).toBe("/journal/j1");
    expect(recordRoute({ kind: "document", id: "d1" }, "done")).toBe(
      "/money/invoices/d1",
    );
    expect(recordRoute({ kind: "document", id: "d1" }, "discarded")).toBeNull();
    expect(recordRoute({ kind: "open_item", id: "o1" })).toBe(
      "/money/incoming",
    );
    expect(recordRoute(null)).toBeNull();
  });
});
