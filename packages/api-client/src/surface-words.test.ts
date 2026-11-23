import { describe, expect, it } from "vitest";

import {
  contextSearch,
  recordFromParams,
  recordFromSearch,
  type RecordRef,
} from "./copilot-record";
import { ApiError } from "./errors";
import {
  decisionErrorText,
  formatAmount,
  needWhen,
  PERMISSION_TEXT,
  relativeWords,
} from "./surface-words";

const NOW = Date.parse("2026-11-18T12:00:00Z");
const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

describe("relativeWords", () => {
  it("reads the same as Intl.RelativeTimeFormat in English, which Hermes does not ship", () => {
    const formatter = new Intl.RelativeTimeFormat("en", { numeric: "auto" });
    const expected = (diff: number): string => {
      const abs = Math.abs(diff);
      if (abs < MINUTE) return "just now";
      if (abs < HOUR)
        return formatter.format(Math.round(diff / MINUTE), "minute");
      if (abs < DAY) return formatter.format(Math.round(diff / HOUR), "hour");
      return formatter.format(Math.round(diff / DAY), "day");
    };
    const offsets: number[] = [];
    for (let minutes = 1; minutes <= 60 * 24; minutes += 7)
      offsets.push(minutes * MINUTE);
    for (let hours = 1; hours <= 24 * 29; hours += 5)
      offsets.push(hours * HOUR);
    offsets.push(
      30 * 1000,
      59_999,
      MINUTE,
      90 * MINUTE,
      36 * HOUR,
      29 * DAY + 11 * HOUR,
    );
    for (const offset of offsets) {
      for (const sign of [1, -1]) {
        const diff = sign * offset;
        expect(
          relativeWords(new Date(NOW + diff).toISOString(), NOW),
          `${diff}`,
        ).toBe(expected(diff));
      }
    }
  });

  it("names yesterday and tomorrow, singular and plural units", () => {
    expect(relativeWords("2026-11-17T12:00:00Z", NOW)).toBe("yesterday");
    expect(relativeWords("2026-11-19T12:00:00Z", NOW)).toBe("tomorrow");
    expect(relativeWords("2026-11-18T11:00:00Z", NOW)).toBe("1 hour ago");
    expect(relativeWords("2026-11-18T14:00:00Z", NOW)).toBe("in 2 hours");
    expect(relativeWords("2026-11-18T11:59:00Z", NOW)).toBe("1 minute ago");
  });

  it("falls back to a date a month out, and to nothing for no date", () => {
    expect(relativeWords("2026-09-01T00:00:00Z", NOW)).toMatch(/2026/);
    expect(relativeWords(null, NOW)).toBeNull();
    expect(relativeWords("nope", NOW)).toBeNull();
  });
});

describe("formatAmount", () => {
  it("puts the code in front of the digits as sent, and shows a dash for a non-amount", () => {
    expect(formatAmount("12500.0000", "INR")).toBe("INR 12500.0000");
    expect(formatAmount("12500.0000", null)).toBe("12500.0000");
    expect(formatAmount("12,500", "USD")).toBe("USD —");
    expect(formatAmount(null, "USD")).toBe("USD —");
  });
});

describe("needWhen", () => {
  it("says when it was asked and when it lapses or lapsed", () => {
    const item = (created: string, expires: string | null) => ({
      created_at: created,
      expires_at: expires,
    });
    expect(
      needWhen(item("2026-11-18T09:00:00Z", "2026-11-19T12:00:00Z"), NOW),
    ).toBe("Asked 3 hours ago · Expires tomorrow");
    expect(
      needWhen(item("2026-11-18T09:00:00Z", "2026-11-17T12:00:00Z"), NOW),
    ).toBe("Asked 3 hours ago · Expired yesterday");
    expect(needWhen(item("2026-11-18T09:00:00Z", null), NOW)).toBe(
      "Asked 3 hours ago",
    );
  });
});

describe("the record an address names", () => {
  const gst: RecordRef = {
    kind: "gst_return",
    id: "2026-04:06AAACM5586C1ZL",
    label: "GST return for 2026-04",
  };

  it("reads the same from a query string and from separate route params", () => {
    expect(recordFromSearch(`?${contextSearch(gst)}`)).toEqual(gst);
    expect(recordFromParams(`${gst.kind}:${gst.id}`, gst.label)).toEqual(gst);
  });

  it("names no record for what the server would not resolve", () => {
    expect(recordFromParams(undefined, "x")).toBeNull();
    expect(recordFromParams("invoice", "x")).toBeNull();
    expect(recordFromParams("memo:1", "x")).toBeNull();
    expect(recordFromParams(`invoice:${"a".repeat(65)}`, "x")).toBeNull();
  });

  it("falls back to the kind's name when the label is missing", () => {
    expect(recordFromParams("party:p1", undefined)).toEqual({
      kind: "party",
      id: "p1",
      label: "Contact",
    });
  });
});

describe("decisionErrorText", () => {
  it("turns every kind of denial into the permission sentence, never a capability code", () => {
    expect(decisionErrorText(new Error("FORBIDDEN"))).toBe(PERMISSION_TEXT);
    expect(decisionErrorText(new ApiError(403, "forbidden", "nope"))).toBe(
      PERMISSION_TEXT,
    );
    expect(decisionErrorText(new Error("capability:workflow:approve"))).toBe(
      PERMISSION_TEXT,
    );
    expect(decisionErrorText(new Error("scope:ledger:write"))).toBe(
      PERMISSION_TEXT,
    );
  });

  it("keeps other reasons as they are, and says nothing was changed for none", () => {
    expect(decisionErrorText(new Error("Period is closed"))).toBe(
      "Period is closed",
    );
    expect(decisionErrorText(new Error(" "))).toBe(
      "That did not go through. Nothing was changed.",
    );
    expect(decisionErrorText("odd")).toBe(
      "That did not go through. Nothing was changed.",
    );
  });

  it("says what to do for a lost session and a lost connection", () => {
    expect(
      decisionErrorText(new ApiError(401, "unauthenticated", "x")),
    ).toMatch(/Sign in again/);
    expect(decisionErrorText(new ApiError(0, "network", "x"))).toMatch(
      /offline/,
    );
  });
});
