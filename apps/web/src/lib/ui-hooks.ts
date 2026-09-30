import { useEffect, useState } from "react";

import { activeTenantId, onWorkspaceChange } from "./active-workspace";

export const DAY_MS = 86_400_000;

/** The currently-active tenant id, re-rendered on every workspace switch so
 * tenant-scoped query keys always point at the live workspace. */
export function useActiveTenant(): string {
  const [tenant, setTenant] = useState(() => activeTenantId() ?? "default");
  useEffect(() => onWorkspaceChange(() => setTenant(activeTenantId() ?? "default")), []);
  return tenant;
}

export function queryError(error: unknown): string {
  return error instanceof Error ? error.message : "Could not load live data.";
}

export function shortDate(iso: string | undefined): string {
  if (!iso) return "—";
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso;
  return date.toLocaleDateString("en-US", { month: "short", day: "numeric" });
}

export function todayLabel(): string {
  return new Date().toLocaleDateString("en-US", {
    weekday: "long",
    month: "long",
    day: "numeric",
  });
}

export function monthLabel(): string {
  return new Date().toLocaleDateString("en-US", { month: "long", year: "numeric" });
}

export function daypart(): string {
  const hour = new Date().getHours();
  return hour < 12 ? "morning" : hour < 17 ? "afternoon" : "evening";
}
