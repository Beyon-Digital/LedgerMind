import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { setBusinessZoneSource } from "@finops/api-client";

import { today as movementDay } from "../features/inventory/movementData";
import { todayIsoDate } from "../features/money-in/model";
import { todayIso } from "../features/reports/period";
import { periodBounds } from "../features/workbench/Workbench";
import { clearWorkspace, resolveActiveWorkspace } from "./active-workspace";
import { createAppQueryClient, workspaceKeys } from "./query";

const profile = (accounting_timezone: string) => ({ accounting_timezone });

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.stubEnv("TZ", "UTC");
  resolveActiveWorkspace({
    tenant_mappings: [{ tenant_id: "t1", label: "Aster" }],
    active_tenant_context: "t1",
  } as never);
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllEnvs();
  setBusinessZoneSource(null);
  clearWorkspace();
});

it("dates forms, reads and reports by the workspace from midnight to 05:30 in India", () => {
  const client = createAppQueryClient();
  client.setQueryData(workspaceKeys.entityProfile("t1"), profile("Asia/Kolkata"));
  for (const at of ["00:00", "02:45", "05:29"]) {
    vi.setSystemTime(new Date(`2027-01-01T${at}:00+05:30`));
    for (const day of [movementDay(), todayIsoDate(), todayIso()]) {
      expect(day, at).toBe("2027-01-01");
    }
    expect(periodBounds("This year"), at).toEqual({ from: "2027-01-01", to: "2027-01-01" });
  }
  vi.setSystemTime(new Date("2026-12-31T23:59:00+05:30"));
  expect(todayIsoDate()).toBe("2026-12-31");
});

it("never dates one workspace by another's zone", () => {
  const client = createAppQueryClient();
  vi.setSystemTime(new Date("2026-12-27T02:00:00+05:30"));
  client.setQueryData(workspaceKeys.entityProfile("t2"), profile("Asia/Kolkata"));
  // The open workspace's own zone is not known yet: this device's day, in UTC.
  expect(todayIsoDate()).toBe("2026-12-26");
  client.setQueryData(workspaceKeys.entityProfile("t1"), profile("Asia/Kolkata"));
  expect(todayIsoDate()).toBe("2026-12-27");
});
