import { describe, expect, it } from "vitest";

import {
  describeRange,
  formatDay,
  isValidIsoDate,
  presetRange,
  rangeProblem,
  todayIso,
} from "./period";

describe("presetRange", () => {
  it("covers the whole current and previous month", () => {
    expect(presetRange("this-month", "2026-11-18", 1)).toEqual({
      start: "2026-11-01",
      end: "2026-11-30",
    });
    expect(presetRange("last-month", "2026-11-18", 1)).toEqual({
      start: "2026-10-01",
      end: "2026-10-31",
    });
    expect(presetRange("last-month", "2026-01-05", 1)).toEqual({
      start: "2025-12-01",
      end: "2025-12-31",
    });
    expect(presetRange("this-month", "2028-02-10", 1).end).toBe("2028-02-29");
  });

  it("follows the fiscal year start month", () => {
    expect(presetRange("this-fiscal-year", "2026-11-18", 4)).toEqual({
      start: "2026-04-01",
      end: "2027-03-31",
    });
    expect(presetRange("this-fiscal-year", "2026-02-18", 4)).toEqual({
      start: "2025-04-01",
      end: "2026-03-31",
    });
    expect(presetRange("this-fiscal-year", "2026-11-18", 1)).toEqual({
      start: "2026-01-01",
      end: "2026-12-31",
    });
  });

  it("uses fiscal quarters", () => {
    expect(presetRange("this-quarter", "2026-11-18", 1)).toEqual({
      start: "2026-10-01",
      end: "2026-12-31",
    });
    expect(presetRange("this-quarter", "2026-05-02", 4)).toEqual({
      start: "2026-04-01",
      end: "2026-06-30",
    });
    // A year starting in February has quarters Feb-Apr, May-Jul, Aug-Oct, Nov-Jan.
    expect(presetRange("this-quarter", "2026-11-18", 2)).toEqual({
      start: "2026-11-01",
      end: "2027-01-31",
    });
    expect(presetRange("this-quarter", "2027-01-10", 2)).toEqual({
      start: "2026-11-01",
      end: "2027-01-31",
    });
  });

  it("falls back to a January year for a bad month", () => {
    expect(presetRange("this-fiscal-year", "2026-11-18", 0).start).toBe("2026-01-01");
  });
});

describe("dates", () => {
  it("formats and describes ranges", () => {
    expect(formatDay("2026-04-01")).toBe("1 Apr 2026");
    expect(describeRange({ start: "2026-04-01", end: "2026-11-30" })).toBe(
      "1 Apr 2026 to 30 Nov 2026",
    );
    expect(formatDay("not a date")).toBe("not a date");
  });

  it("validates calendar dates and ranges", () => {
    expect(isValidIsoDate("2026-02-29")).toBe(false);
    expect(isValidIsoDate("2028-02-29")).toBe(true);
    expect(isValidIsoDate("")).toBe(false);
    expect(rangeProblem("", "2026-01-01")).toMatch(/start and an end/);
    expect(rangeProblem("2026-02-01", "2026-01-01")).toMatch(/on or before/);
    expect(rangeProblem("2026-01-01", "2026-01-01")).toBeNull();
  });

  it("reads today from the local calendar", () => {
    expect(todayIso(new Date(2026, 10, 3, 23, 59))).toBe("2026-11-03");
  });
});
