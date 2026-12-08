import { describe, expect, it } from "vitest";

import {
  NO_STREAK,
  liveStreak,
  moneyShare,
  recordDay,
  todayChecks,
  todayProgress,
} from "./today";

const clear = {
  needsYou: 0,
  bankToReview: 0,
  overdueInvoices: 0,
  overdueBills: 0,
};

describe("today", () => {
  it("closes only when every check is known and done", () => {
    expect(todayProgress(todayChecks(clear))).toEqual({
      done: 4,
      total: 4,
      allClear: true,
    });
    expect(
      todayProgress(todayChecks({ ...clear, bankToReview: null })),
    ).toEqual({
      done: 3,
      total: 3,
      allClear: false,
    });
    const busy = todayChecks({ ...clear, needsYou: 3, overdueBills: 1 });
    expect(busy.map((c) => c.state)).toEqual([
      "3 to decide",
      "All clear",
      "All clear",
      "1 overdue",
    ]);
    expect(todayProgress(busy).allClear).toBe(false);
  });

  it("counts days in a row, across a month end, and drops a missed day", () => {
    let streak = recordDay(NO_STREAK, "2026-11-30", true);
    streak = recordDay(streak, "2026-11-30", true);
    expect(streak.days).toBe(1);
    streak = recordDay(streak, "2026-12-01", true);
    expect(streak.days).toBe(2);
    expect(recordDay(streak, "2026-12-02", false)).toBe(streak);
    expect(liveStreak(streak, "2026-12-02")).toBe(2);
    expect(liveStreak(streak, "2026-12-03")).toBe(0);
    expect(recordDay(streak, "2026-12-05", true).days).toBe(1);
  });

  it("sizes bars from exact money without overflowing", () => {
    expect(moneyShare("50.0000", "200.0000")).toBe(0.25);
    expect(moneyShare("-200.0000", "200.0000")).toBe(1);
    expect(moneyShare("1.0000", "0.0000")).toBe(0);
    expect(
      moneyShare("999999999999999999.0000", "999999999999999999.0000"),
    ).toBe(1);
  });
});
