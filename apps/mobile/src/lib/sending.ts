//! Sending an issued document to its customer: cache keys, and refusals and
//! states in the web's words (`features/sending/api`).

import {
  ApiError,
  documentsOutReason,
  type DocumentDelivery,
} from "@finops/api-client";

import { workspaceKeys } from "./query";

export const sendingKeys = {
  document: (tenant: string, id: string) =>
    [...workspaceKeys.tenant(tenant), "sending", "document", id] as const,
  preferences: (tenant: string, party: string) =>
    [...workspaceKeys.tenant(tenant), "sending", "preferences", party] as const,
};

const NO_WORDS = documentsOutReason("a reason with no words of its own");

/** Why sending was refused, or null when there are no words for it. */
export function sendingRefusal(error: unknown): string | null {
  if (!(error instanceof ApiError)) return null;
  if (error.message.includes("capability:"))
    return "Your role here can’t do this.";
  const words = documentsOutReason(error.message.replace(/[()\s"{}]+/g, ":"));
  return words && words !== NO_WORDS ? words : null;
}

export const DELIVERY: Record<
  DocumentDelivery["status"],
  { label: string; tone: "neutral" | "success" | "danger" }
> = {
  QUEUED: { label: "Queued", tone: "neutral" },
  DELIVERED: { label: "Sent", tone: "success" },
  DEAD: { label: "Not sent", tone: "danger" },
  CANCELLED: { label: "Cancelled", tone: "neutral" },
};

export const opened = (views: number): string =>
  views === 0
    ? "Not opened"
    : views === 1
      ? "Opened once"
      : `Opened ${views} times`;

/** A day and a time, on this phone's clock. */
export function when(iso: string): string {
  const date = new Date(iso);
  return Number.isNaN(date.getTime())
    ? ""
    : date.toLocaleString(undefined, {
        month: "short",
        day: "numeric",
        hour: "numeric",
        minute: "2-digit",
      });
}
