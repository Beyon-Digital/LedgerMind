//! An accounting firm on the phone: the firms a person belongs to, a firm's
//! clients with the worker's summary, and joining a firm from a member link.
//! Managing a firm (team, assignments, attaching clients) is on the web.
//!
//! These routes act as the signed-in person and belong to no workspace, so
//! their cache entries are session-scoped: a workspace switch keeps them and
//! sign-out removes them.

import { useQuery } from "@tanstack/react-query";
import {
  CLIENT_STATUS_LABELS,
  clientStatuses,
  firmApi,
  type FirmClient,
  type FirmClientStatus,
} from "@finops/api-client";

import { readAccessToken } from "./auth";
import { stale, workspaceKeys } from "./query";

export const firmKeys = {
  all: () => [...workspaceKeys.sessionAll(), "firm"] as const,
  firms: () => [...firmKeys.all(), "firms"] as const,
  clients: (firmId: string) => [...firmKeys.all(), firmId, "clients"] as const,
};

/** The firms the signed-in person belongs to. A person in none gets an empty
 * list; where firms do not exist (a workspace on this computer) the read
 * fails and Menu simply shows no Clients. */
export function useFirms() {
  return useQuery({
    queryKey: firmKeys.firms(),
    staleTime: stale.tenants,
    retry: false,
    enabled: !!readAccessToken(),
    queryFn: ({ signal }) => firmApi.firms({ signal }),
  });
}

// ---------------------------------------------------------------------------
// a client's status, in words
// ---------------------------------------------------------------------------

/** The filters above the list. A client can be in more than one. */
export type ClientFilter = "ALL" | FirmClientStatus;

/** The one word a row states; `WAITING` is a client not summarised yet. */
export type ClientStatus = FirmClientStatus | "WAITING";

export function clientMatches(
  client: FirmClient,
  filter: ClientFilter,
): boolean {
  return filter === "ALL" || clientStatuses(client.summary).includes(filter);
}

/** What the row says first: work waiting for a person outranks money that is
 * late, and both outrank nothing to do. */
export function clientStatus(client: FirmClient): ClientStatus {
  return clientStatuses(client.summary)[0] ?? "WAITING";
}

export const STATUS_WORDS: Record<ClientStatus, string> = {
  ...CLIENT_STATUS_LABELS,
  WAITING: "No summary yet",
};

const DATE = /\d{4}-\d{2}-\d{2}/;

function dayMonthYear(isoDate: string): string {
  const date = new Date(`${isoDate}T00:00:00Z`);
  if (Number.isNaN(date.getTime())) return isoDate;
  return date.toLocaleDateString(undefined, {
    day: "numeric",
    month: "short",
    year: "numeric",
    timeZone: "UTC",
  });
}

/** The close state in words. The server sends a state, a date the books are
 * closed to, or both; anything else is shown as plain words, never a code. */
export function closeWords(state: string | null | undefined): string | null {
  const value = state?.trim();
  if (!value) return null;
  const date = DATE.exec(value)?.[0];
  if (date) return `Closed to ${dayMonthYear(date)}`;
  const words = value.toLowerCase().replace(/[_-]+/g, " ").trim();
  if (!words) return null;
  if (words === "open" || words === "not started") return "Books open";
  if (words === "closed" || words === "completed") return "Books closed";
  return `Close ${words}`;
}

/** "As of 10:42" today, "As of 24 Dec" before that. */
export function asOf(refreshedAt: string, now: Date = new Date()): string {
  const taken = new Date(refreshedAt);
  if (Number.isNaN(taken.getTime())) return "";
  const sameDay = taken.toDateString() === now.toDateString();
  return `As of ${
    sameDay
      ? taken.toLocaleTimeString(undefined, {
          hour: "numeric",
          minute: "2-digit",
        })
      : taken.toLocaleDateString(undefined, { day: "numeric", month: "short" })
  }`;
}

// ---------------------------------------------------------------------------
// a member link opened while signed out
// ---------------------------------------------------------------------------

let pendingFirmLink: string | null = null;

/** A firm link opened while signed out waits, in memory only, for sign-in. */
export function rememberFirmLink(token: string): void {
  pendingFirmLink = token;
}

export function takeFirmLink(): string | null {
  const token = pendingFirmLink;
  pendingFirmLink = null;
  return token;
}
