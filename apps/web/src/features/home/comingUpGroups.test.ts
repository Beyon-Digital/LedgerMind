import { dayHeading, groupByDay } from "@finops/api-client";
import { describe, expect, it } from "vitest";

import { comingItem } from "./surfaceWorld";

describe("dayHeading", () => {
  it("reads a calendar date as a date, so no time zone can move it", () => {
    expect(dayHeading({ date: "2026-11-22", overdue: false })).toBe("Sun, Nov 22");
    expect(dayHeading({ date: "2026-12-31", overdue: false })).toBe("Thu, Dec 31");
  });

  it("puts everything overdue under one heading, in words", () => {
    expect(dayHeading({ date: "2026-11-01", overdue: true })).toBe("Overdue");
    expect(dayHeading({ date: "2026-11-09", overdue: true })).toBe("Overdue");
  });

  it("keeps a date it cannot read as it came", () => {
    expect(dayHeading({ date: "soon", overdue: false })).toBe("soon");
  });
});

describe("groupByDay", () => {
  it("groups consecutive items of one day and keeps the server's order", () => {
    const items = [
      comingItem({ key: "a", date: "2026-11-10", overdue: true }),
      comingItem({ key: "b", date: "2026-11-12", overdue: true }),
      comingItem({ key: "c", date: "2026-11-22" }),
      comingItem({ key: "d", date: "2026-11-22" }),
      comingItem({ key: "e", date: "2026-11-23" }),
    ];
    const groups = groupByDay(items);
    expect(groups.map((g) => g.heading)).toEqual(["Overdue", "Sun, Nov 22", "Mon, Nov 23"]);
    expect(groups.map((g) => g.items.map((i) => i.key))).toEqual([["a", "b"], ["c", "d"], ["e"]]);
    expect(groupByDay([])).toEqual([]);
  });
});
