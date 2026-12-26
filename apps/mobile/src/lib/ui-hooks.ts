import { useSyncExternalStore } from "react";

import { ApiError } from "@finops/api-client";
import { activeTenantId, onWorkspaceChange } from "./workspace";
import { CHANGED_AFTER_RECORDING, changedAfterRecording } from "./attempt-key";

/** The active tenant as React state — re-renders on workspace switch. */
export function useActiveTenant(): string {
  return useSyncExternalStore(
    onWorkspaceChange,
    () => activeTenantId() ?? "default",
    () => activeTenantId() ?? "default",
  );
}

/** A user-presentable message for any error — ApiError keeps the server's
 * message; unknowns collapse to a generic line (no raw stack text). */
export function queryError(error: unknown): string {
  if (changedAfterRecording(error)) return CHANGED_AFTER_RECORDING;
  if (error instanceof ApiError) return error.message;
  if (error instanceof Error) return error.message;
  return "Something went wrong.";
}

const DAY_MS = 86_400_000;

/** "Sep 30" style short date for list rows. Date-only values are
 * wire dates — rendered in UTC so they never shift a day back. */
export function shortDate(iso: string): string {
  const dateOnly = iso.length === 10;
  const date = new Date(dateOnly ? `${iso}T00:00:00Z` : iso);
  if (Number.isNaN(date.getTime())) return iso;
  return date.toLocaleDateString(undefined, {
    month: "short",
    day: "numeric",
    ...(dateOnly ? { timeZone: "UTC" } : {}),
  });
}

/** "September 2026" — report/KPI period subtitle. */
export function monthLabel(now: Date = new Date()): string {
  return now.toLocaleDateString(undefined, { month: "long", year: "numeric" });
}

/** "Today" for the mobile overview greeting. */
export function todayLabel(now: Date = new Date()): string {
  return now.toLocaleDateString(undefined, {
    weekday: "long",
    month: "short",
    day: "numeric",
  });
}

export function daypart(now: Date = new Date()): string {
  const hour = now.getHours();
  if (hour < 12) return "morning";
  if (hour < 17) return "afternoon";
  return "evening";
}

export { DAY_MS };
