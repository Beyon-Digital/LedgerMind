import fc from "fast-check";
import { describe, expect, it } from "vitest";

import {
  MAX_LABEL,
  NO_RECORDS,
  RECORD_KINDS,
  contextRefOf,
  contextSearch,
  currentRecord,
  recordFromSearch,
  recordKindWords,
  recordReducer,
  type RecordRef,
} from "./copilot-record";

const invoice: RecordRef = { kind: "invoice", id: "a1", label: "INV-1" };
const bill: RecordRef = { kind: "bill", id: "b1", label: "VB-1" };

describe("the context reference a message carries", () => {
  it("is the record's kind, id and label", () => {
    expect(contextRefOf(invoice)).toEqual({ kind: "invoice", id: "a1", label: "INV-1" });
  });

  it("names every kind in words, never by its code", () => {
    for (const kind of RECORD_KINDS) {
      expect(recordKindWords(kind)).toMatch(/^[A-Z][A-Za-z]+( [A-Za-z]+)*$/);
      expect(recordKindWords(kind)).not.toContain("_");
    }
  });
});

describe("the address the chip travels in", () => {
  it("round-trips a record, including a GST return whose id holds a colon", () => {
    const gst: RecordRef = {
      kind: "gst_return",
      id: "2026-04:06AAACM5586C1ZL",
      label: "GST return for 2026-04",
    };
    for (const record of [invoice, gst]) {
      expect(recordFromSearch(`?${contextSearch(record)}`)).toEqual(record);
    }
  });

  it("falls back to the kind's name when the label is missing, and trims a long one", () => {
    expect(recordFromSearch("?context=party:p1")).toEqual({
      kind: "party",
      id: "p1",
      label: "Contact",
    });
    const long = recordFromSearch(`?context=item:i1&label=${"x".repeat(300)}`);
    expect(Array.from(long?.label ?? "")).toHaveLength(MAX_LABEL);
  });

  it("names no record for anything the server would not resolve", () => {
    for (const search of [
      "",
      "?context=",
      "?context=invoice",
      "?context=:a1",
      "?context=invoice:",
      "?context=media:m1",
      "?context=journal_entry:j1",
      `?context=invoice:${"x".repeat(65)}`,
    ]) {
      expect(recordFromSearch(search), search).toBeNull();
    }
  });

  it("never yields a kind outside the resolvable set, whatever the address says", () => {
    fc.assert(
      fc.property(fc.string(), fc.string(), fc.string(), (kind, id, label) => {
        const found = recordFromSearch(
          `?${new URLSearchParams({ context: `${kind}:${id}`, label }).toString()}`,
        );
        if (found) expect(RECORD_KINDS as readonly string[]).toContain(found.kind);
      }),
      { numRuns: 200 },
    );
  });
});

describe("the records on screen", () => {
  it("shows the newest registered record and falls back when it goes", () => {
    let state = recordReducer(NO_RECORDS, { type: "register", record: invoice });
    state = recordReducer(state, { type: "register", record: bill });
    expect(currentRecord(state)).toEqual(bill);
    state = recordReducer(state, { type: "unregister", record: bill });
    expect(currentRecord(state)).toEqual(invoice);
    state = recordReducer(state, { type: "unregister", record: invoice });
    expect(currentRecord(state)).toBeNull();
  });

  it("registers a record once and updates its label in place", () => {
    let state = recordReducer(NO_RECORDS, { type: "register", record: invoice });
    state = recordReducer(state, {
      type: "register",
      record: { ...invoice, label: "INV-1 (paid)" },
    });
    expect(state.registered).toHaveLength(1);
    expect(currentRecord(state)?.label).toBe("INV-1 (paid)");
  });

  it("remembers a removal only while the record stays on screen", () => {
    let state = recordReducer(NO_RECORDS, { type: "register", record: invoice });
    state = recordReducer(state, { type: "remove", key: "invoice:a1" });
    expect(currentRecord(state)).toBeNull();
    // A new label for the same record does not bring the chip back.
    state = recordReducer(state, { type: "register", record: { ...invoice, label: "Renamed" } });
    expect(currentRecord(state)).toBeNull();
    state = recordReducer(state, { type: "unregister", record: invoice });
    state = recordReducer(state, { type: "register", record: invoice });
    expect(currentRecord(state)).toEqual(invoice);
  });

  it("puts a change handed to Copilot in the chip, even one the person removed, until the page changes", () => {
    const change: RecordRef = { kind: "ai_action", id: "ap1", label: "Journal 1" };
    let state = recordReducer(NO_RECORDS, { type: "register", record: invoice });
    state = recordReducer(state, { type: "ask", record: change });
    expect(currentRecord(state)).toEqual(change);
    state = recordReducer(state, { type: "remove", key: "ai_action:ap1" });
    expect(currentRecord(state)).toEqual(invoice);
    // Choosing "Correct" on the same change again brings its chip back.
    state = recordReducer(state, { type: "ask", record: change });
    expect(currentRecord(state)).toEqual(change);
    // Leaving the page takes it with it; the screen's own record stays.
    state = recordReducer(state, { type: "leave" });
    expect(currentRecord(state)).toEqual(invoice);
    expect(state.asked).toEqual([]);
    expect(recordReducer(state, { type: "leave" })).toBe(state);
  });

  it("ignores the removal of a record that is not on screen", () => {
    const state = recordReducer(NO_RECORDS, { type: "remove", key: "invoice:nope" });
    expect(state).toBe(NO_RECORDS);
  });
});
