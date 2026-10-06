import { describe, expect, it } from "vitest";

import {
  matchAllocations,
  matchNeedsDecision,
  matchProducedPayment,
  rightAllocations,
  sessionCloseReady,
} from "./bankingLib";

const MATCH = {
  allocations: {
    allocations: [
      {
        side: "left",
        kind: "bank.statement_line",
        id: "l1",
        amount: "-25.0000",
        currency: "USD",
        observed_residual: "0.0000",
        observed_version: "1",
      },
      {
        side: "right",
        kind: "open_item",
        id: "o1",
        amount: "25.0000",
        currency: "USD",
        observed_residual: "0.0000",
        observed_version: "3",
      },
      {
        side: "right",
        kind: "book.journal_line",
        id: "j1",
        amount: "0.0000",
        currency: "USD",
        observed_residual: "0.0000",
        observed_version: "1",
      },
      { id: "skipped-no-side" },
    ],
  },
} as Parameters<typeof matchAllocations>[0];

describe("matchAllocations", () => {
  it("unwraps the nested allocations envelope", () => {
    const all = matchAllocations(MATCH);
    expect(all).toHaveLength(3);
    expect(all.filter((a) => a.side === "left")).toHaveLength(1);
    expect(rightAllocations(MATCH)).toHaveLength(2);
  });

  it("accepts a bare array too", () => {
    expect(matchAllocations({ allocations: [] })).toEqual([]);
    expect(matchAllocations({ allocations: null })).toEqual([]);
  });
});

describe("matchNeedsDecision", () => {
  it("only PROPOSED/CONFIRMED still need a human", () => {
    expect(matchNeedsDecision("PROPOSED")).toBe(true);
    expect(matchNeedsDecision("CONFIRMED")).toBe(true);
    expect(matchNeedsDecision("COMMITTED")).toBe(false);
    expect(matchNeedsDecision("REJECTED")).toBe(false);
  });
});

describe("matchProducedPayment", () => {
  it("reads payment ids out of the produced payload", () => {
    expect(matchProducedPayment({ payments: [{ payment_id: "p1" }, "p2"] })).toEqual(["p1", "p2"]);
    expect(matchProducedPayment(null)).toEqual([]);
    expect(matchProducedPayment({})).toEqual([]);
  });
});

describe("sessionCloseReady", () => {
  it("requires an OPEN session with every line resolved", () => {
    expect(sessionCloseReady({ status: "OPEN", lines_total: 3, lines_resolved: 3 })).toBe(true);
    expect(sessionCloseReady({ status: "OPEN", lines_total: 3, lines_resolved: 2 })).toBe(false);
    expect(sessionCloseReady({ status: "OPEN", lines_total: 0, lines_resolved: 0 })).toBe(false);
    expect(sessionCloseReady({ status: "CLOSED", lines_total: 3, lines_resolved: 3 })).toBe(false);
  });
});
