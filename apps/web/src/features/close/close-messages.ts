//! Plain-words messages for the close setup, reopen and fiscal-year flows.
//!
//! The typed client throws `Error(receipt.error_reason ?? error_code)`, and the
//! server's reasons are short machine tokens (`approval_expired`,
//! `calendar_moved:2027-01-01`, `capability:entity:manage`). People never see
//! those: every known token becomes a sentence with a recovery step, and an
//! unknown one becomes a generic "nothing changed" line.

import type { IconName } from "@finops/icons";
import { ApiError } from "@finops/api-client";

/** The kind of a reopen failure, so the dialog can pick the right recovery. */
export type ReopenFailureKind =
  | "not_closed"
  | "decided"
  | "expired"
  | "stale"
  | "self_approval"
  | "permission"
  | "reason"
  | "other";

export interface ReopenFailure {
  kind: ReopenFailureKind;
  text: string;
}

/** The reason text without the transport's `[CODE] ` prefix. */
function reasonText(error: unknown): string {
  const text = error instanceof Error ? error.message : String(error ?? "");
  return text.replace(/^\[[A-Z_]+\]\s*/, "").trim();
}

function rawMessage(error: unknown): string {
  return reasonText(error).toLowerCase();
}

/** A server token such as `already_decided` or `capability:entity:manage`. */
function looksLikeToken(message: string): boolean {
  return /^[a-z0-9_.:|-]+$/.test(message);
}

/** The caller lacks the capability or authority for this command. */
export function isPermissionDenied(error: unknown): boolean {
  if (error instanceof ApiError && (error.status === 403 || error.code === "FORBIDDEN")) {
    return true;
  }
  const message = rawMessage(error);
  return (
    message.startsWith("capability:") ||
    message === "forbidden" ||
    message === "not_an_approver" ||
    message.includes("permission denied")
  );
}

const GENERIC = "That did not complete. Nothing was changed, so it is safe to try again.";

/** The text for an error whose cause is not one of the named cases. Never a
 * raw token or identifier. */
export function plainError(error: unknown): string {
  const message = reasonText(error);
  if (!message || looksLikeToken(message.toLowerCase())) return GENERIC;
  return message;
}

export function checklistFailure(error: unknown): string {
  if (isPermissionDenied(error)) return "Only a workspace owner can set up the checklist.";
  return plainError(error);
}

export function reopenFailure(error: unknown): ReopenFailure {
  const message = rawMessage(error);
  if (message.startsWith("period_not_closed")) {
    return {
      kind: "not_closed",
      text: "This period is not closed, so there is nothing to reopen. Reload to see where it stands.",
    };
  }
  if (message === "already_decided") {
    return {
      kind: "decided",
      text: "This approval was already decided. Request again if the period is still closed.",
    };
  }
  if (message === "self_approval") {
    return {
      kind: "self_approval",
      text: "Waiting for another person with permission to approve.",
    };
  }
  if (message === "approval_expired" || message === "approval_revoked") {
    return { kind: "expired", text: "This approval expired. Request again." };
  }
  if (message === "approval_consumed") {
    return { kind: "decided", text: "This approval was already used. Request again." };
  }
  if (
    message === "source_version_moved" ||
    message === "approval_digest_mismatch" ||
    message.startsWith("approvals:") ||
    (error instanceof ApiError && error.code === "VERSION_CONFLICT")
  ) {
    return {
      kind: "stale",
      text: "This period changed since the request. Request again.",
    };
  }
  if (message === "reason_bound") {
    return { kind: "reason", text: "Give a reason of 1 to 500 characters." };
  }
  if (isPermissionDenied(error)) {
    return {
      kind: "permission",
      text: "You do not have permission to do this. Ask a workspace owner.",
    };
  }
  return { kind: "other", text: plainError(error) };
}

export function fiscalYearFailure(error: unknown): { text: string; reload: boolean } {
  const message = rawMessage(error);
  if (message.startsWith("calendar_moved")) {
    return { text: "Another year was opened already. Reload.", reload: true };
  }
  if (message === "calendar_already_far_ahead") {
    return { text: "The calendar already runs well ahead.", reload: false };
  }
  if (isPermissionDenied(error)) {
    return { text: "Only someone who can close periods can open a fiscal year.", reload: false };
  }
  return { text: plainError(error), reload: false };
}

// ---------------------------------------------------------------------------
// Dates
// ---------------------------------------------------------------------------

const ISO_DATE = /^\d{4}-\d{2}-\d{2}/;

/** "2027-01-01" to "Jan 1, 2027". Falls back to the input when it is not a date. */
export function plainDate(iso: string): string {
  if (!ISO_DATE.test(iso)) return iso;
  const date = new Date(`${iso.slice(0, 10)}T00:00:00Z`);
  if (Number.isNaN(date.getTime())) return iso;
  return new Intl.DateTimeFormat("en-US", { dateStyle: "medium", timeZone: "UTC" }).format(date);
}

/** When an approval lapses, in words. Null when the server gave no expiry. */
export function expiryText(expiresAt: string | null, now: Date = new Date()): string | null {
  if (!expiresAt) return null;
  const at = new Date(expiresAt);
  if (Number.isNaN(at.getTime())) return null;
  if (at.getTime() <= now.getTime()) return "This request has expired.";
  const when = new Intl.DateTimeFormat("en-US", { dateStyle: "medium", timeStyle: "short" }).format(
    at,
  );
  return `This request expires on ${when}.`;
}

export interface FiscalYearSummary {
  code: string;
  start: string;
  periods: number;
}

/** One row per fiscal year, newest first. */
export function summarizeYears(
  periods: ReadonlyArray<{ year_code: string; start_date: string }>,
): FiscalYearSummary[] {
  const years = new Map<string, FiscalYearSummary>();
  for (const p of periods) {
    const start = p.start_date.slice(0, 10);
    const existing = years.get(p.year_code);
    if (!existing) years.set(p.year_code, { code: p.year_code, start, periods: 1 });
    else {
      existing.periods += 1;
      if (start < existing.start) existing.start = start;
    }
  }
  return [...years.values()].sort((a, b) => b.start.localeCompare(a.start));
}

/** The next year starts where the latest period ends. Null with no calendar. */
export function nextFiscalYearStart(periods: ReadonlyArray<{ end_date: string }>): string | null {
  let latest: string | null = null;
  for (const p of periods) {
    const end = p.end_date.slice(0, 10);
    if (!ISO_DATE.test(end)) continue;
    if (latest === null || end > latest) latest = end;
  }
  return latest;
}

/** `FY2027` for a year that starts 2027-01-01. */
export function fiscalYearLabel(startDate: string): string {
  return `FY${startDate.slice(0, 4)}`;
}

const CHECK_ICONS: Record<string, IconName> = {
  BANK_RECONCILIATION: "bank",
  AR_AP_CONTROL_TIE_OUT: "link",
  INVENTORY_GL_TIE_OUT: "inventory",
  SUSPENSE_REVIEW: "search",
  SCHEDULED_POSTINGS: "calendar",
  INTERCOMPANY_BALANCE: "group",
  CONTROL_FINDINGS: "shield",
  OPEN_WORK_ITEMS: "tasks",
};

/** The picture for a close check, by what it checks. */
export function checkIcon(kind: string): IconName {
  return CHECK_ICONS[kind] ?? "check";
}
