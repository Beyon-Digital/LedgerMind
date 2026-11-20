import {
  dateInOpenPeriod,
  dayBefore,
  itemTitle,
  memberName,
  openBounds,
  openPeriodsWords,
  orderForReview,
  standing,
  undoRefusal,
  undoSentence,
} from "@finops/api-client";
import fc from "fast-check";
import { describe, expect, it } from "vitest";

import { ASHA, doneItem, ME } from "./surfaceWorld";
import { compensationLink, recordHref } from "./doneForYouWords";

const NOW = Date.parse("2026-11-20T12:00:00Z");
const members = [
  { membership_id: "m1", user_id: ME, label: "Me", is_you: true },
  { membership_id: "m2", user_id: ASHA, label: " Asha ", is_you: false },
] as never[];

describe("itemTitle", () => {
  it("names the change, and never an identifier", () => {
    expect(itemTitle(doneItem())).toBe("Post a journal of 1200.0000 INR dated 2026-11-18");
    expect(itemTitle(doneItem({ readable: null }))).toBe("A change Copilot made");
    expect(itemTitle(doneItem({ readable: { nonsense: true } }))).toBe("A change Copilot made");
  });
});

describe("orderForReview", () => {
  it("puts unchecked rows first and keeps each group in the server's order", () => {
    const rows = [
      doneItem({ approval_id: "a", state: "reviewed" }),
      doneItem({ approval_id: "b" }),
      doneItem({ approval_id: "c", state: "undone" }),
      doneItem({ approval_id: "d" }),
    ];
    expect(orderForReview(rows).map((r) => r.approval_id)).toEqual(["b", "d", "a", "c"]);
  });
});

describe("orderForReview and where a row was first seen", () => {
  it("keeps a row in its first group after its state changes", () => {
    const rows = [
      doneItem({ approval_id: "a" }),
      doneItem({ approval_id: "b", state: "reviewed" }),
      doneItem({ approval_id: "c" }),
    ];
    const seen = new Map([
      ["a", true],
      ["b", true],
      ["c", true],
    ]);
    expect(orderForReview(rows, seen).map((r) => r.approval_id)).toEqual(["a", "b", "c"]);
    expect(orderForReview(rows).map((r) => r.approval_id)).toEqual(["a", "c", "b"]);
  });
});

describe("compensationLink", () => {
  it("links the record an undo wrote, and not a discarded draft", () => {
    const by = { user_id: ME, name: "Me" };
    expect(
      compensationLink(
        doneItem({
          state: "undone",
          undone: { by, at: null, record: { kind: "journal", id: "j9" } },
        }),
      ),
    ).toEqual({ href: "/app/tools/journal/j9", label: "Open the reversal" });
    expect(
      compensationLink(
        doneItem({
          state: "reversed_separately",
          compensated: { by, at: null, record: { kind: "open_item", id: "o1" } },
        }),
      ),
    ).toEqual({ href: "/app/money/incoming", label: "Open the resolved item" });
    expect(
      compensationLink(
        doneItem({
          state: "discarded",
          compensated: { by, at: null, record: { kind: "document", id: "h1" } },
        }),
      ),
    ).toBeNull();
    expect(compensationLink(doneItem())).toBeNull();
  });
});

describe("recordHref", () => {
  it("links the records that have a screen, and not a discarded draft", () => {
    expect(recordHref({ kind: "journal", id: "j 1" })).toBe("/app/tools/journal/j%201");
    expect(recordHref({ kind: "document", id: "h1" })).toBe("/app/money/invoices/h1");
    expect(recordHref({ kind: "document", id: "h1" }, "discarded")).toBeNull();
    expect(recordHref({ kind: "open_item", id: "o1" })).toBe("/app/money/incoming");
    expect(recordHref(null)).toBeNull();
  });
});

describe("memberName and standing", () => {
  it("says you for the signed-in member, the label for another, a teammate when unknown", () => {
    expect(memberName(ME, members)).toBe("you");
    expect(memberName(ASHA, members)).toBe("Asha");
    expect(memberName("u-unknown", members)).toBe("a teammate");
    expect(memberName(ASHA)).toBe("a teammate");
  });

  it("reads each state in one line that names the person and when", () => {
    const at = "2026-11-20T10:00:00Z";
    expect(standing(doneItem(), members, NOW)).toBeNull();
    expect(
      standing(
        doneItem({ state: "reviewed", reviewed: { by: { user_id: ME, name: "Me" }, at } }),
        members,
        NOW,
      ),
    ).toBe("Reviewed by you, 2 hours ago");
    expect(
      standing(
        doneItem({
          state: "undone",
          state_words: "Undone",
          undone: {
            by: { user_id: ASHA, name: "Asha Rao" },
            at,
            record: { kind: "journal", id: "j" },
          },
        }),
        [],
        NOW,
      ),
    ).toBe("Undone by Asha Rao, 2 hours ago");
    expect(
      standing(
        doneItem({
          state: "dispute_resolved",
          state_words: "Dispute resolved",
          compensated: { by: null, at: null, record: { kind: "open_item", id: "o" } },
        }),
        members,
        NOW,
      ),
    ).toBe("Dispute resolved");
  });
});

describe("undoSentence", () => {
  it("says what each compensator does before anyone confirms", () => {
    expect(undoSentence("journal.reverse")).toMatch(/reversing journal/);
    expect(undoSentence("commercial.document.discard")).toMatch(/discards the draft/);
    expect(undoSentence("receivables.open_item.resolve_dispute")).toMatch(/resolves the dispute/);
    expect(undoSentence(undefined)).toBe("This reverses the change.");
  });
});

describe("undoRefusal", () => {
  it("names the period the server refused and allows another date", () => {
    expect(undoRefusal("period:0f1e:state=CLOSED:name=2026-03")).toEqual({
      words: "The period 2026-03 is not open. Choose a date in an open period.",
      retry: true,
    });
    expect(undoRefusal("no_covering_period:book:2027-01-01").retry).toBe(true);
  });

  it("ends in fixed words for what no other date can fix, never a code", () => {
    for (const reason of [
      "journal_carries_tax",
      "document_not_a_draft",
      "undo_not_available",
      "date_not_applicable",
      "capability:journal.reverse",
      "scope:ledger:write",
      "FORBIDDEN",
    ]) {
      const refusal = undoRefusal(reason);
      expect(refusal.retry).toBe(false);
      expect(refusal.words).not.toContain(reason);
    }
  });

  it("lets an unknown failure be tried again, and says nothing changed", () => {
    expect(undoRefusal("")).toEqual({
      words: "Undo did not go through. Nothing was changed.",
      retry: true,
    });
  });
});

describe("open periods", () => {
  const nov = { name: "2026-11", start_date: "2026-11-01", end_date: "2026-12-01" };
  const jan = { name: "2027-01", start_date: "2027-01-01T00:00:00Z", end_date: "2027-02-01" };

  it("counts a date in a period that starts on or before it and ends after it", () => {
    expect(dateInOpenPeriod("2026-11-01", [nov])).toBe(true);
    expect(dateInOpenPeriod("2026-11-30", [nov])).toBe(true);
    expect(dateInOpenPeriod("2026-12-01", [nov])).toBe(false);
    expect(dateInOpenPeriod("2026-10-31", [nov])).toBe(false);
    expect(dateInOpenPeriod("2026-12-15", [nov, jan])).toBe(false);
    expect(dateInOpenPeriod("2027-01-05", [nov, jan])).toBe(true);
    expect(dateInOpenPeriod("2026-11-05", [])).toBe(false);
  });

  it("bounds the field by the first start and the last day of the last period", () => {
    expect(openBounds([jan, nov])).toEqual({ min: "2026-11-01", max: "2027-01-31" });
    expect(openBounds([])).toBeNull();
  });

  it("lists a few periods by name and summarises many", () => {
    expect(openPeriodsWords([jan, nov])).toBe("Open periods: 2026-11, 2027-01.");
    const many = Array.from({ length: 6 }, (_, i) => ({
      name: `P${i}`,
      start_date: `2026-0${i + 1}-01`,
      end_date: `2026-0${i + 2}-01`,
    }));
    expect(openPeriodsWords(many)).toBe("6 periods are open, from P0 to P5.");
    expect(openPeriodsWords([])).toBeNull();
  });

  it("finds the day before across month and year ends", () => {
    expect(dayBefore("2026-12-01")).toBe("2026-11-30");
    expect(dayBefore("2027-01-01T00:00:00Z")).toBe("2026-12-31");
    expect(dayBefore("2028-03-01")).toBe("2028-02-29");
  });

  it("agrees with the half-open rule for any generated period and date", () => {
    const day = fc
      .integer({ min: Date.UTC(2020, 0, 1), max: Date.UTC(2030, 0, 1) })
      .map((ms) => new Date(ms).toISOString().slice(0, 10));
    fc.assert(
      fc.property(day, day, day, (a, b, probe) => {
        const [start, end] = a <= b ? [a, b] : [b, a];
        const inside = dateInOpenPeriod(probe, [{ name: "P", start_date: start, end_date: end }]);
        expect(inside).toBe(start <= probe && probe < end);
      }),
      { numRuns: 200 },
    );
  });
});
