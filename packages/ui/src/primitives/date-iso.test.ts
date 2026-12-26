import fc from "fast-check";
import { afterEach, describe, expect, it } from "vitest";

import {
  addDays,
  addMonths,
  clampIsoDate,
  datePattern,
  daysInMonth,
  firstDayOfWeek,
  formatDisplayDate,
  fullDateLabel,
  monthCaption,
  monthGrid,
  parseIsoDate,
  parseTypedDate,
  toIsoDate,
  todayIsoDate,
  weekdayNames,
  weekdayOf,
} from "./date-iso";

/** Any real calendar day in the supported years, as ISO text. */
const anyIsoDate = fc
  .record({
    year: fc.integer({ min: 1000, max: 9999 }),
    month: fc.integer({ min: 1, max: 12 }),
    day: fc.integer({ min: 1, max: 31 }),
  })
  .filter(({ year, month, day }) => day <= daysInMonth(year, month))
  .map(toIsoDate);

const locales = ["en-IN", "en-US", "en-GB", "de-DE", "fr-FR", "ja-JP", "sv-SE", "hi-IN", "ar-EG"];

describe("ISO calendar dates", () => {
  it("reads only strict YYYY-MM-DD text that names a real day", () => {
    expect(parseIsoDate("2026-12-25")).toEqual({ year: 2026, month: 12, day: 25 });
    expect(parseIsoDate("2024-02-29")).toEqual({ year: 2024, month: 2, day: 29 });
    for (const bad of [
      "2026-02-29",
      "2026-13-01",
      "2026-00-10",
      "2026-04-31",
      "2026-1-5",
      "26-01-05",
      "2026-12-25T00:00:00Z",
      " 2026-12-25",
      "0999-01-01",
      "",
      null,
      undefined,
    ]) {
      expect(parseIsoDate(bad)).toBeNull();
    }
  });

  it("writes parts back as the same text it read", () => {
    fc.assert(
      fc.property(anyIsoDate, (iso) => {
        expect(toIsoDate(parseIsoDate(iso)!)).toBe(iso);
      }),
      { numRuns: 200 },
    );
  });

  it("moves by days across month, year and leap boundaries", () => {
    expect(addDays("2026-12-31", 1)).toBe("2027-01-01");
    expect(addDays("2027-01-01", -1)).toBe("2026-12-31");
    expect(addDays("2024-02-28", 1)).toBe("2024-02-29");
    expect(addDays("2026-02-28", 1)).toBe("2026-03-01");
    expect(addDays("2026-03-29", 7)).toBe("2026-04-05");
    // The edge of the supported years is a wall, not a wrap.
    expect(addDays("9999-12-31", 1)).toBe("9999-12-31");
    expect(addDays("1000-01-01", -1)).toBe("1000-01-01");
  });

  it("undoes a move by days", () => {
    fc.assert(
      fc.property(anyIsoDate, fc.integer({ min: -400, max: 400 }), (iso, amount) => {
        const moved = addDays(iso, amount);
        fc.pre(moved !== iso || amount === 0);
        expect(addDays(moved, -amount)).toBe(iso);
      }),
      { numRuns: 200 },
    );
  });

  it("moves by months and holds the day to the month's length", () => {
    expect(addMonths("2026-01-31", 1)).toBe("2026-02-28");
    expect(addMonths("2024-01-31", 1)).toBe("2024-02-29");
    expect(addMonths("2026-12-15", 1)).toBe("2027-01-15");
    expect(addMonths("2026-01-15", -1)).toBe("2025-12-15");
    expect(addMonths("2024-02-29", 12)).toBe("2025-02-28");
    expect(addMonths("2026-03-31", -12)).toBe("2025-03-31");
    expect(addMonths("9999-12-01", 1)).toBe("9999-12-01");
  });

  it("knows the weekday without the viewer's zone", () => {
    expect(weekdayOf("2026-12-25")).toBe(5);
    expect(weekdayOf("2026-03-01")).toBe(0);
    expect(weekdayOf("2000-01-01")).toBe(6);
  });

  it("holds a date inside a range", () => {
    expect(clampIsoDate("2026-05-10", "2026-04-01", "2027-03-31")).toBe("2026-05-10");
    expect(clampIsoDate("2026-03-10", "2026-04-01", "2027-03-31")).toBe("2026-04-01");
    expect(clampIsoDate("2027-05-10", "2026-04-01", "2027-03-31")).toBe("2027-03-31");
    expect(clampIsoDate("2027-05-10", null, null)).toBe("2027-05-10");
  });

  it("lays a month out as six weeks from the week's first day", () => {
    // December 2026 starts on a Tuesday.
    const mondayFirst = monthGrid(2026, 12, 1);
    expect(mondayFirst).toHaveLength(6);
    expect(mondayFirst.every((week) => week.length === 7)).toBe(true);
    expect(mondayFirst[0]).toEqual([
      null,
      "2026-12-01",
      "2026-12-02",
      "2026-12-03",
      "2026-12-04",
      "2026-12-05",
      "2026-12-06",
    ]);
    const sundayFirst = monthGrid(2026, 12, 0);
    expect(sundayFirst[0]!.slice(0, 3)).toEqual([null, null, "2026-12-01"]);
    const days = mondayFirst.flat().filter((cell) => cell !== null);
    expect(days).toHaveLength(31);
    expect(days.at(-1)).toBe("2026-12-31");
    // February 2026 starts on a Sunday and fills four weeks exactly.
    expect(monthGrid(2026, 2, 0).flat().filter(Boolean)).toHaveLength(28);
  });
});

describe("locale display and typed entry", () => {
  it("writes a date in the locale's order, always in Gregorian years and Latin digits", () => {
    expect(formatDisplayDate("2026-03-05", "en-IN")).toBe("05/03/2026");
    expect(formatDisplayDate("2026-03-05", "en-GB")).toBe("05/03/2026");
    expect(formatDisplayDate("2026-03-05", "en-US")).toBe("03/05/2026");
    expect(formatDisplayDate("2026-03-05", "de-DE")).toBe("05.03.2026");
    expect(formatDisplayDate("2026-03-05", "ja-JP")).toBe("2026/03/05");
    expect(formatDisplayDate("2026-03-05", "sv-SE")).toBe("2026-03-05");
    // Not the Buddhist year 2569, and not Arabic-Indic digits.
    expect(formatDisplayDate("2026-03-05", "th-TH")).toBe("05/03/2026");
    expect(formatDisplayDate("2026-03-05", "ar-EG")).toMatch(/^[\d/.-]+$/);
    expect(formatDisplayDate("not a date", "en-IN")).toBe("");
  });

  it("gives the written shape as a hint", () => {
    expect(datePattern("en-IN")).toBe("DD/MM/YYYY");
    expect(datePattern("en-US")).toBe("MM/DD/YYYY");
    expect(datePattern("de-DE")).toBe("DD.MM.YYYY");
    expect(datePattern("ja-JP")).toBe("YYYY/MM/DD");
  });

  it("reads typed dates in the locale's order, with any usual separator", () => {
    expect(parseTypedDate("25/12/2026", "en-IN")).toBe("2026-12-25");
    expect(parseTypedDate("5/3/2026", "en-IN")).toBe("2026-03-05");
    expect(parseTypedDate("5/3/2026", "en-US")).toBe("2026-05-03");
    expect(parseTypedDate("25.12.2026", "en-IN")).toBe("2026-12-25");
    expect(parseTypedDate("25-12-2026", "en-IN")).toBe("2026-12-25");
    expect(parseTypedDate("25 12 2026", "en-IN")).toBe("2026-12-25");
    expect(parseTypedDate("  25/12/2026  ", "en-IN")).toBe("2026-12-25");
    expect(parseTypedDate("25.12.2026.", "de-DE")).toBe("2026-12-25");
    expect(parseTypedDate("2026/12/25", "ja-JP")).toBe("2026-12-25");
  });

  it("reads ISO and other year-first dates in every locale", () => {
    for (const locale of locales) {
      expect(parseTypedDate("2026-12-25", locale)).toBe("2026-12-25");
      expect(parseTypedDate("2026/3/5", locale)).toBe("2026-03-05");
    }
  });

  it("reads a two-digit year as this century and digits typed with no separators", () => {
    expect(parseTypedDate("25/12/26", "en-IN")).toBe("2026-12-25");
    expect(parseTypedDate("12/25/26", "en-US")).toBe("2026-12-25");
    expect(parseTypedDate("25122026", "en-IN")).toBe("2026-12-25");
    expect(parseTypedDate("12252026", "en-US")).toBe("2026-12-25");
    expect(parseTypedDate("251226", "en-IN")).toBe("2026-12-25");
    expect(parseTypedDate("20261225", "ja-JP")).toBe("2026-12-25");
  });

  it("refuses text that is not a real day", () => {
    for (const bad of [
      "",
      "   ",
      "tomorrow",
      "25 Dec 2026",
      "31/02/2026",
      "29/02/2026",
      "32/01/2026",
      "01/13/2026",
      "25/12",
      "25/12/2026/1",
      "25/12/202",
      "25/12/20266",
      "125/12/2026",
      "2512202",
      "0/0/0000",
      "1e3/1/1",
      "+25/12/2026",
    ]) {
      expect(parseTypedDate(bad, "en-IN")).toBeNull();
    }
    // Month first in the United States: there is no month 25.
    expect(parseTypedDate("25/12/2026", "en-US")).toBeNull();
  });

  it("reads back everything it writes, in every locale", () => {
    fc.assert(
      fc.property(anyIsoDate, fc.constantFrom(...locales), (iso, locale) => {
        expect(parseTypedDate(formatDisplayDate(iso, locale), locale)).toBe(iso);
      }),
      { numRuns: 300 },
    );
  });

  it("names months, days and weekdays in the locale", () => {
    expect(monthCaption(2026, 12, "en-IN")).toBe("December 2026");
    expect(monthCaption(2026, 3, "de-DE")).toBe("März 2026");
    // Punctuation is the runtime's (ICU's) and differs between versions.
    expect(fullDateLabel("2026-12-25", "en-GB")).toMatch(/^Friday,? 25 December 2026$/);
    expect(fullDateLabel("2026-12-25", "en-US")).toMatch(/^Friday, December 25, 2026$/);
    expect(weekdayNames("en-GB", 1).map((name) => name.long)).toEqual([
      "Monday",
      "Tuesday",
      "Wednesday",
      "Thursday",
      "Friday",
      "Saturday",
      "Sunday",
    ]);
    expect(weekdayNames("en-US", 0).map((name) => name.short)).toEqual([
      "Sun",
      "Mon",
      "Tue",
      "Wed",
      "Thu",
      "Fri",
      "Sat",
    ]);
  });

  it("starts the week where the locale does, and on Monday when it cannot tell", () => {
    expect(firstDayOfWeek("en-US")).toBe(0);
    expect(firstDayOfWeek("en-GB")).toBe(1);
    expect(firstDayOfWeek("de-DE")).toBe(1);
    expect(firstDayOfWeek("not a locale")).toBe(1);
  });

  it("falls back to the runtime's locale for a tag it does not know", () => {
    expect(parseTypedDate("2026-12-25", "not a locale")).toBe("2026-12-25");
    expect(formatDisplayDate("2026-12-25", "not a locale")).toMatch(/2026/);
  });
});

describe("time zones", () => {
  const original = process.env.TZ;
  afterEach(() => {
    if (original === undefined) delete process.env.TZ;
    else process.env.TZ = original;
  });

  // UTC+14, UTC-11, a half-hour zone, and one with daylight saving; each with
  // its offset from UTC in minutes on 1 January, as `getTimezoneOffset` gives it.
  const zones: [string, number][] = [
    ["Pacific/Kiritimati", -840],
    ["Pacific/Pago_Pago", 660],
    ["Asia/Kolkata", -330],
    ["America/Los_Angeles", 480],
  ];

  it.each(zones)("gives the same answers in %s", (zone, offset) => {
    process.env.TZ = zone;
    // Proves the zone took effect in this process, so the checks below mean something.
    expect(new Date(Date.UTC(2026, 0, 1)).getTimezoneOffset()).toBe(offset);

    expect(formatDisplayDate("2026-12-25", "en-IN")).toBe("25/12/2026");
    expect(parseTypedDate("25/12/2026", "en-IN")).toBe("2026-12-25");
    expect(fullDateLabel("2026-01-01", "en-GB")).toMatch(/^Thursday,? 1 January 2026$/);
    expect(monthCaption(2026, 1, "en-GB")).toBe("January 2026");
    expect(weekdayOf("2026-01-01")).toBe(4);
    expect(addDays("2026-03-08", 1)).toBe("2026-03-09");
    expect(addDays("2026-11-01", -1)).toBe("2026-10-31");
    expect(addMonths("2026-10-31", 1)).toBe("2026-11-30");
    expect(monthGrid(2026, 3, 0)[1]![0]).toBe("2026-03-08");
    fc.assert(
      fc.property(anyIsoDate, (iso) => {
        expect(parseTypedDate(formatDisplayDate(iso, "en-IN"), "en-IN")).toBe(iso);
        expect(addDays(addDays(iso, 1), -1) === iso || addDays(iso, 1) === iso).toBe(true);
      }),
      { numRuns: 100 },
    );
  });

  it("takes today from the viewer's own calendar", () => {
    // 23:30 on 31 December in Los Angeles is already 1 January in UTC.
    process.env.TZ = "America/Los_Angeles";
    expect(todayIsoDate(new Date(2026, 11, 31, 23, 30))).toBe("2026-12-31");
    expect(todayIsoDate(new Date(Date.UTC(2027, 0, 1, 7, 30)))).toBe("2026-12-31");
    // 00:30 on 1 January in Kiritimati is still 31 December in UTC.
    process.env.TZ = "Pacific/Kiritimati";
    expect(todayIsoDate(new Date(Date.UTC(2026, 11, 31, 10, 30)))).toBe("2027-01-01");
  });
});
