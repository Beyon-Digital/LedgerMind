import { describe, expect, it } from "vitest";

import {
  badAmount,
  blankItem,
  emptyEntry,
  gapSide,
  isReadable,
  plainAmount,
  toBatch,
  withLine,
  yearStart,
} from "./openingModel";

const party = { id: "p1", label: "Orbit" };

describe("opening balances as they are typed", () => {
  it("reads amounts with grouping and refuses what is not one", () => {
    expect(plainAmount("1,50,000.25")).toBe("150000.25");
    for (const good of ["", "0.5", "1,000", "12.3456"]) expect(badAmount(good)).toBe(false);
    for (const bad of ["abc", "-5", "1.23456", "1.2.3", "12.", ".5"]) {
      expect(badAmount(bad), bad).toBe(true);
    }
  });

  it("keeps one side for an account and drops a cleared one", () => {
    let entry = withLine(emptyEntry("2026-04-01"), "1000", "debit", "50");
    entry = withLine(entry, "1000", "credit", "70");
    expect(entry.lines).toEqual({ "1000": { debit: "", credit: "70" } });
    // Clearing the empty side leaves the other alone.
    entry = withLine(entry, "1000", "debit", "");
    expect(entry.lines).toEqual({ "1000": { debit: "", credit: "70" } });
    expect(withLine(entry, "1000", "credit", "").lines).toEqual({});
  });

  it("sends only what holds something, in account order", () => {
    let entry = withLine(emptyEntry("2026-04-01"), "2000", "credit", "1,000");
    entry = withLine(entry, "1000", "debit", "1000");
    entry = {
      ...entry,
      payables: [
        blankItem(),
        {
          ...blankItem(),
          party,
          reference: " B-1 ",
          document_date: "2026-03-01",
          due_date: "2026-03-31",
          amount: "1,000",
        },
      ],
    };
    expect(toBatch(entry)).toEqual({
      as_of_date: "2026-04-01",
      lines: [
        { account_number: "1000", debit: "1000" },
        { account_number: "2000", credit: "1000" },
      ],
      receivables: [],
      payables: [
        {
          party_id: "p1",
          reference: "B-1",
          document_date: "2026-03-01",
          due_date: "2026-03-31",
          amount: "1000",
        },
      ],
    });
  });

  it("is not sent to be checked while a row is half filled in", () => {
    const entry = withLine(emptyEntry("2026-04-01"), "1000", "debit", "10");
    expect(isReadable(entry)).toBe(true);
    expect(isReadable(emptyEntry("2026-04-01"))).toBe(false);
    expect(isReadable({ ...entry, as_of_date: null })).toBe(false);
    expect(isReadable({ ...entry, receivables: [blankItem()] })).toBe(true);
    expect(isReadable({ ...entry, receivables: [{ ...blankItem(), party }] })).toBe(false);
    expect(isReadable(withLine(entry, "1100", "debit", "ten"))).toBe(false);
  });

  it("starts at the financial year today is in", () => {
    expect(yearStart("2026-12-25", 4)).toBe("2026-04-01");
    expect(yearStart("2026-02-10", 4)).toBe("2025-04-01");
    expect(yearStart("2026-02-10", 1)).toBe("2026-01-01");
  });

  it("says which side has more", () => {
    expect(gapSide("0.0000")).toBe("balanced");
    expect(gapSide("0.2500")).toBe("debit");
    expect(gapSide("-10.0000")).toBe("credit");
  });
});
