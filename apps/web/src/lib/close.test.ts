import { describe, expect, it } from "vitest";

import type { FiscalPeriodRead } from "@finops/api-client";
import {
  advisoryChecks,
  blockingChecks,
  checkDetailText,
  checkTitle,
  commitStages,
  decodeReadiness,
  decodeRun,
  isBlocked,
  isGreenCheck,
  pickClosePeriod,
  resolutionForCheck,
  verdictLabel,
  type CheckOutcome,
} from "./close";

const outcome = (over: Partial<CheckOutcome> = {}): CheckOutcome => ({
  check_key: "bank_reconciliation",
  kind: "BANK_RECONCILIATION",
  level: "HARD",
  verdict: "PASS",
  source_version: null,
  detail: null,
  ...over,
});

const period = (seq: number, state: string): FiscalPeriodRead => ({
  id: `p-${seq}`,
  fiscal_year_id: "fy-1",
  year_code: "FY26",
  book_id: "book-1",
  seq,
  name: `M${seq}`,
  start_date: `2026-${String(seq).padStart(2, "0")}-01`,
  end_date: `2026-${String(seq).padStart(2, "0")}-28`,
  state,
  version: 1,
  created_at: "2026-01-01T00:00:00+00:00",
});

describe("close pure helpers", () => {
  it("treats only PASS/WAIVED as green", () => {
    expect(isGreenCheck(outcome({ verdict: "PASS" }))).toBe(true);
    expect(isGreenCheck(outcome({ verdict: "WAIVED" }))).toBe(true);
    expect(isGreenCheck(outcome({ verdict: "FAIL" }))).toBe(false);
    expect(isGreenCheck(outcome({ verdict: "STALE" }))).toBe(false);
    expect(isGreenCheck(outcome({ verdict: "UNAVAILABLE" }))).toBe(false);
  });

  it("collects HARD non-green checks plus named hard_blockers", () => {
    const results = [
      outcome({ check_key: "a", verdict: "FAIL" }),
      outcome({ check_key: "b", verdict: "PASS" }),
      outcome({ check_key: "c", level: "SOFT", verdict: "FAIL" }),
      outcome({ check_key: "d", verdict: "PASS" }),
    ];
    const blockers = blockingChecks({ results, hard_blockers: ["d"] });
    expect(blockers.map((b) => b.check_key).sort()).toEqual(["a", "d"]);
    expect(isBlocked({ results, hard_blockers: [] })).toBe(true);
    expect(isBlocked({ results: [outcome({ verdict: "PASS" })], hard_blockers: [] })).toBe(false);
  });

  it("keeps advisory (SOFT) failures out of the blocker set", () => {
    const results = [
      outcome({ check_key: "soft1", level: "SOFT", verdict: "FAIL" }),
      outcome({ check_key: "hard1", verdict: "PASS" }),
    ];
    expect(blockingChecks({ results, hard_blockers: [] })).toEqual([]);
    expect(advisoryChecks({ results })).toHaveLength(1);
  });

  it("picks the earliest OPEN period, else the earliest SOFT_CLOSED", () => {
    const periods = [period(3, "OPEN"), period(1, "OPEN"), period(2, "CLOSED")];
    expect(pickClosePeriod(periods)?.id).toBe("p-1");
    expect(pickClosePeriod([period(2, "SOFT_CLOSED"), period(1, "CLOSED")])?.id).toBe("p-2");
    expect(pickClosePeriod([period(1, "CLOSED"), period(2, "LOCKED")])).toBeNull();
  });

  it("maps period state to the remaining commit stages", () => {
    expect(commitStages("OPEN")).toEqual(["SOFT_CLOSED", "CLOSED"]);
    expect(commitStages("SOFT_CLOSED")).toEqual(["CLOSED"]);
    expect(commitStages("CLOSED")).toEqual([]);
    expect(commitStages("LOCKED")).toEqual([]);
  });

  it("humanizes check keys without hiding unknown ones", () => {
    expect(checkTitle({ check_key: "bank_reconciliation", kind: "BANK_RECONCILIATION" })).toBe(
      "Bank Reconciliation",
    );
    expect(checkTitle({ check_key: "custom_check_x", kind: "" })).toBe("Custom Check X");
  });

  it("maps known check kinds to resolution surfaces and leaves unknown ones blank", () => {
    expect(resolutionForCheck("BANK_RECONCILIATION")?.href).toBe("/app/money/bank?view=reconcile");
    expect(resolutionForCheck("OPEN_WORK_ITEMS")?.href).toBe("/app/tasks");
    expect(resolutionForCheck("SOMETHING_NEW")).toBeNull();
  });

  it("renders check detail verbatim — objects flatten, never drop values", () => {
    expect(checkDetailText(null)).toBeNull();
    expect(checkDetailText("plain")).toBe("plain");
    expect(checkDetailText(3)).toBe("3");
    expect(checkDetailText({ difference: "1200.0000", currency: "INR" })).toBe(
      "difference: 1200.0000 · currency: INR",
    );
  });

  it("labels verdicts for the row badge", () => {
    expect(verdictLabel("PASS")).toBe("Passed");
    expect(verdictLabel("STALE")).toContain("Stale");
    expect(verdictLabel("UNAVAILABLE")).toBe("Unavailable");
  });
});

describe("close wire decoders", () => {
  it("decodes a run row defensively", () => {
    const run = decodeRun({
      run_id: "r-1",
      book_id: "b-1",
      fiscal_period_id: "p-1",
      definition_id: "d-1",
      definition_version: 2,
      status: "OPEN",
      row_version: 7,
    });
    expect(run).toMatchObject({ run_id: "r-1", row_version: 7, status: "OPEN" });
    expect(decodeRun(null).run_id).toBe("");
  });

  it("decodes a readiness result with its blocker set", () => {
    const r = decodeReadiness({
      snapshot_id: "s-1",
      run_id: "r-1",
      book_head: 42,
      results: [{ check_key: "x", kind: "BANK_RECONCILIATION", level: "HARD", verdict: "FAIL" }],
      hard_blockers: ["x"],
    });
    expect(r.results).toHaveLength(1);
    expect(r.hard_blockers).toEqual(["x"]);
    expect(r.book_head).toBe(42);
  });
});
