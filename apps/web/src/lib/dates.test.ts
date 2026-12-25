import { afterEach, describe, expect, it, vi } from "vitest";

import { savedOn } from "../features/ask/MemoryNotesCard";
import { expiryText, plainDate } from "../features/close/close-messages";
import { monthWords } from "../features/home/CashFlowChart";
import { fmtDate, fmtDateTime } from "../features/workbench/helpers";
import { formatDate, setDateLocale } from "./dates";
import { shortDate } from "./ui-hooks";

const DAY = { day: "numeric", month: "short", year: "numeric" } as const;
const MOMENT = { ...DAY, hour: "2-digit", minute: "2-digit", hour12: false } as const;

const zone = process.env.TZ;
afterEach(() => {
  vi.restoreAllMocks();
  if (zone === undefined) delete process.env.TZ;
  else process.env.TZ = zone;
});

describe("formatDate", () => {
  it("writes a date the way the given locale does", () => {
    expect(formatDate("2026-10-05", DAY, "en-US")).toBe("Oct 5, 2026");
    expect(formatDate("2026-10-05", DAY, "en-IN")).toBe("5 Oct 2026");
    expect(formatDate(new Date("2026-10-05T12:00:00Z"), { year: "numeric" }, "en-IN")).toBe("2026");
  });

  it("uses the person's own locale until one is set", () => {
    const made = vi.spyOn(Intl, "DateTimeFormat");
    setDateLocale(undefined);
    formatDate("2026-10-05", DAY);
    expect(made).toHaveBeenLastCalledWith(undefined, expect.objectContaining(DAY));

    setDateLocale("en-IN");
    expect(formatDate("2026-10-05", DAY)).toBe("5 Oct 2026");
    // A locale named in the call wins over the one that is set.
    expect(formatDate("2026-10-05", DAY, "en-US")).toBe("Oct 5, 2026");
  });

  it("keeps a calendar date on its own day in every time zone", () => {
    for (const TZ of ["America/Los_Angeles", "Asia/Kolkata", "Pacific/Kiritimati"]) {
      process.env.TZ = TZ;
      expect(formatDate("2026-10-05", DAY, "en-US")).toBe("Oct 5, 2026");
      expect(formatDate("2026-10-05", { weekday: "long" }, "en-US")).toBe("Monday");
    }
  });

  it("shows a moment on the viewer's own clock", () => {
    process.env.TZ = "America/Los_Angeles";
    expect(formatDate("2026-10-05T02:30:00+00:00", MOMENT, "en-US")).toBe("Oct 4, 2026, 19:30");
    process.env.TZ = "Asia/Kolkata";
    expect(formatDate("2026-10-05T20:30:00+00:00", MOMENT, "en-US")).toBe("Oct 6, 2026, 02:00");
  });

  it("has nothing to say for no date or for something that is not one", () => {
    expect(formatDate(null, DAY)).toBeNull();
    expect(formatDate(undefined, DAY)).toBeNull();
    expect(formatDate("", DAY)).toBeNull();
    expect(formatDate("not-a-date", DAY)).toBeNull();
    expect(formatDate("2026-13-45", DAY)).toBeNull();
  });
});

describe("the app's own date helpers", () => {
  it("follow the locale that is set, not a fixed one", () => {
    setDateLocale("en-IN");
    expect(shortDate("2026-10-05")).toBe("5 Oct");
    expect(fmtDate("2026-10-05")).toBe("5 Oct 2026");
    expect(plainDate("2027-01-01")).toBe("1 Jan 2027");
    expect(monthWords("2026-10", true)).toBe("Oct 2026");
    process.env.TZ = "Asia/Kolkata";
    expect(savedOn("2026-10-05T06:00:00+00:00")).toBe("5 Oct 2026");
    expect(fmtDateTime("2026-10-05T14:32:11+00:00")).toBe("5 Oct · 20:02");
    // The case of "pm" and the space before it vary with the runtime's locale data.
    expect(expiryText("2026-11-19T10:00:00Z", new Date("2026-11-18T10:00:00Z"))).toMatch(
      /^This request expires on 19 Nov 2026, 3:30\spm\.$/i,
    );
  });

  it("keep a calendar date on its own day west of UTC", () => {
    process.env.TZ = "America/Los_Angeles";
    expect(shortDate("2026-10-05")).toBe("Oct 5");
    expect(fmtDate("2026-10-05")).toBe("Oct 5, 2026");
    expect(plainDate("2027-01-01")).toBe("Jan 1, 2027");
    expect(monthWords("2026-10")).toBe("Oct");
  });

  it("keep their own words for a missing or unreadable date", () => {
    expect(shortDate(undefined)).toBe("—");
    expect(shortDate("soon")).toBe("soon");
    expect(fmtDateTime("soon")).toBe("soon");
    expect(savedOn("soon")).toBe("");
    expect(monthWords("soon")).toBe("soon");
  });
});
