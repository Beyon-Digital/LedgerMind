import { afterEach, describe, expect, it, vi } from "vitest";

import {
  businessToday,
  dayIn,
  indiaToday,
  setBusinessZoneSource,
} from "./business-day";

afterEach(() => {
  setBusinessZoneSource(null);
  vi.useRealTimers();
  vi.unstubAllEnvs();
});

/** Every quarter of an hour from 00:00 to 05:30 on 27 December in India. */
const earlyMorning = Array.from(
  { length: 23 },
  (_, i) => new Date(Date.parse("2026-12-27T00:00:00+05:30") + i * 15 * 60_000),
);

describe("the workspace's day", () => {
  it("is today in India from midnight to 05:30, while UTC still says yesterday", () => {
    setBusinessZoneSource(() => "Asia/Kolkata");
    expect(earlyMorning.at(-1)!.toISOString()).toBe("2026-12-27T00:00:00.000Z");
    for (const now of earlyMorning) {
      expect(businessToday(now), now.toISOString()).toBe("2026-12-27");
      expect(indiaToday(now), now.toISOString()).toBe("2026-12-27");
    }
    const before = new Date("2026-12-26T23:59:59+05:30");
    expect(businessToday(before)).toBe("2026-12-26");
    expect(indiaToday(before)).toBe("2026-12-26");
  });

  it("starts the month and the financial year at midnight in India", () => {
    setBusinessZoneSource(() => "Asia/Calcutta");
    expect(businessToday(new Date("2027-04-01T00:05:00+05:30"))).toBe(
      "2027-04-01",
    );
  });

  it("follows the workspace, not the device", () => {
    vi.stubEnv("TZ", "America/New_York");
    const now = new Date("2026-12-27T02:00:00+05:30");
    setBusinessZoneSource(() => "Asia/Kolkata");
    expect(businessToday(now)).toBe("2026-12-27");
    setBusinessZoneSource(() => "America/Los_Angeles");
    expect(businessToday(now)).toBe("2026-12-26");
  });

  it("uses the device's day until the zone is known, and for one it cannot read", () => {
    vi.stubEnv("TZ", "Asia/Kolkata");
    const now = new Date("2026-12-27T02:00:00+05:30");
    expect(businessToday(now)).toBe("2026-12-27");
    // UTC is what a workspace holds when nobody gave it a zone.
    for (const unknown of [null, undefined, "", "UTC", "Not/AZone"]) {
      setBusinessZoneSource(() => unknown);
      expect(businessToday(now), String(unknown)).toBe("2026-12-27");
    }
  });

  it("asks for the zone each time, so another workspace is never dated by the last", () => {
    let zone = "Asia/Kolkata";
    setBusinessZoneSource(() => zone);
    const now = new Date("2026-12-27T02:00:00+05:30");
    expect(businessToday(now)).toBe("2026-12-27");
    zone = "America/New_York";
    expect(businessToday(now)).toBe("2026-12-26");
  });

  it("reads the clock when no moment is given", () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-12-27T00:30:00+05:30"));
    setBusinessZoneSource(() => "Asia/Kolkata");
    expect(businessToday()).toBe("2026-12-27");
    expect(dayIn("UTC")).toBe("2026-12-26");
  });
});
