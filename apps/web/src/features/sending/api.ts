//! What the sending screens share: cache keys, addresses and refusals in words.

import {
  ApiError,
  documentsOutReason,
  type DocumentDelivery,
  type RecurringTemplate,
  type ReminderTone,
} from "@finops/api-client";

import { workspaceKeys } from "../../lib/query";
import { DROPPED, reasonOf } from "../setup/api";

export const SENDER_HREF = "/app/settings/sender";
export const REMINDERS_HREF = "/app/sales/reminders";
export const RECURRING_HREF = "/app/sales/recurring";
export const recurringHref = (id: string): string => `${RECURRING_HREF}/${encodeURIComponent(id)}`;
export const sendHref = (headerId: string): string =>
  `/app/money/invoices/${encodeURIComponent(headerId)}/send`;

export const PAGE = "mx-auto flex w-full max-w-app flex-col gap-6";

export const sendingKeys = {
  all: (tenant: string) => [...workspaceKeys.tenant(tenant), "sending"] as const,
  sender: (tenant: string) => [...sendingKeys.all(tenant), "sender"] as const,
  document: (tenant: string, id: string) => [...sendingKeys.all(tenant), "document", id] as const,
  preferences: (tenant: string, party: string) =>
    [...sendingKeys.all(tenant), "preferences", party] as const,
  policy: (tenant: string) => [...sendingKeys.all(tenant), "policy"] as const,
  upcoming: (tenant: string) => [...sendingKeys.all(tenant), "upcoming"] as const,
  recurring: (tenant: string) => [...sendingKeys.all(tenant), "recurring"] as const,
  occurrences: (tenant: string, id: string) =>
    [...sendingKeys.recurring(tenant), id, "occurrences"] as const,
};

const PROFILE_FIELDS: Record<string, string> = {
  business_name: "Enter the business name.",
  country: "Enter the country as two letters, like IN.",
  upi_id: "Enter the UPI ID as name@handle.",
  reply_to_email: "Enter one email address.",
  address_lines: "Use at most four address lines.",
  bank: "Enter the account number.",
  logo: "Choose a PNG or JPEG of at most 40 KB.",
};

const SCHEDULE_FIELDS: Record<string, string> = {
  stages: "Use 1 to 6 reminders, from 60 days before to 365 days after.",
  stages_out_of_order: "Two reminders fall on the same day.",
  minimum_open_amount: "Enter an amount with up to four decimals.",
  send_hour: "Choose an hour.",
};

/** What to tell a person when something about sending is refused. */
export function sendingRefusal(error: unknown, fallback: string): string {
  if (!(error instanceof ApiError)) return fallback;
  const reason = reasonOf(error);
  const profile = /sender_profile_invalid:([a-z_]+)/.exec(reason)?.[1];
  if (profile) return PROFILE_FIELDS[profile] ?? "Check the details and save again.";
  const schedule = /dunning_policy_invalid:([a-z_]+)/.exec(reason)?.[1];
  if (schedule) return SCHEDULE_FIELDS[schedule] ?? "Check the schedule and save again.";
  const line = /recurring_line_invalid:(\d+)/.exec(reason)?.[1];
  if (line) return `Check line ${Number(line) + 1}.`;
  if (/version_conflict|revision_conflict|expected_revision/.test(reason)) {
    return "Someone changed this meanwhile. It has been read again.";
  }
  if (/capability:/.test(reason)) return "Your role here can’t do this.";
  // The shared words answer this for a reason they do not know.
  const words = documentsOutReason(reason);
  if (words && words !== "It could not be sent.") return words;
  if (error.status === 409) return "Someone changed this meanwhile. It has been read again.";
  if (error.status === 0 || error.status >= 500) return DROPPED;
  if (error.status === 403 && error.code === "FORBIDDEN" && !reason) {
    return "Your role here can’t do this.";
  }
  return fallback;
}

export const DELIVERY_WORDS: Record<DocumentDelivery["status"], string> = {
  QUEUED: "Queued",
  DELIVERED: "Sent",
  DEAD: "Not sent",
  CANCELLED: "Cancelled",
};

export const TONE_WORDS: Record<ReminderTone, string> = {
  FRIENDLY: "Friendly",
  FIRM: "Firm",
  FINAL: "Final",
};

export const LIFECYCLE_WORDS: Record<RecurringTemplate["lifecycle"], string> = {
  ACTIVE: "Active",
  SUSPENDED: "Paused",
  COMPLETED: "Finished",
  CANCELLED: "Cancelled",
};

const FREQUENCIES: Record<string, string> = {
  MONTHLY: "Every month",
  QUARTERLY: "Every quarter",
  ANNUAL: "Every year",
};
export const FREQUENCY_OPTIONS = Object.entries(FREQUENCIES).map(([value, label]) => ({
  value,
  label,
}));

export function frequencyWords(frequency: string): string {
  const words = frequency.toLowerCase().replace(/_/g, " ");
  return FREQUENCIES[frequency] ?? words.charAt(0).toUpperCase() + words.slice(1);
}

/** "3 days before", "on the due date", "7 days after". */
export function offsetWords(days: number): string {
  if (days === 0) return "On the due date";
  const count = Math.abs(days);
  return `${count} day${count === 1 ? "" : "s"} ${days < 0 ? "before" : "after"}`;
}
