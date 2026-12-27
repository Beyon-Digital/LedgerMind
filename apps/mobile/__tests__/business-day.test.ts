import { indiaToday, setBusinessZoneSource } from "@finops/api-client";

import { today } from "../src/components/command-sheet";
import { periodRange } from "../src/lib/items";
import { createAppQueryClient, workspaceKeys } from "../src/lib/query";
import { todayIsoDate } from "../src/screens/money/model";

const late = "America/Los_Angeles";

afterEach(() => {
  setBusinessZoneSource(null);
});

const open = (accounting_timezone: string) =>
  createAppQueryClient().setQueryData(workspaceKeys.entityProfile(), {
    accounting_timezone,
  });

it("dates every sheet by the workspace from midnight to 05:30 in India", () => {
  open("Asia/Kolkata");
  for (const at of ["00:00", "02:45", "05:29", "05:30"]) {
    const now = new Date(`2027-01-01T${at}:00+05:30`);
    expect(today(now)).toBe("2027-01-01");
    expect(todayIsoDate(now)).toBe("2027-01-01");
    expect(indiaToday(now).slice(0, 7)).toBe("2027-01");
  }
  expect(today(new Date("2026-12-31T23:59:00+05:30"))).toBe("2026-12-31");
});

it("follows the workspace and not the phone", () => {
  open(late);
  expect(today(new Date("2027-01-01T02:45:00+05:30"))).toBe("2026-12-31");
});

it("holds exactly the days of the period, ending on the day it is given", () => {
  expect(periodRange("30", "2026-06-30")).toEqual({
    from: "2026-06-01",
    to: "2026-06-30",
  });
});
