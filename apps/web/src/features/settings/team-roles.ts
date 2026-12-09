//! Words for team roles and team-call errors. Kept apart from the panel so the
//! Access card and the join page speak the same language.

import type { IconName } from "@finops/icons";
import { ApiError } from "@finops/api-client";

export const ROLE_OPTIONS = [
  {
    value: "COMPANY_OWNER",
    label: "Owner",
  },
  {
    value: "FINANCE_MANAGER",
    label: "Finance manager",
  },
  {
    value: "DATA_ENTRY",
    label: "Data entry",
  },
  {
    value: "EXTERNAL_AUDITOR",
    label: "Auditor",
  },
  {
    value: "CA_PARTNER",
    label: "Accountant (CA)",
  },
] as const;

const ROLE_ICONS: Record<string, IconName> = {
  COMPANY_OWNER: "shield",
  FINANCE_MANAGER: "treasury",
  DATA_ENTRY: "document",
  EXTERNAL_AUDITOR: "audit",
  CA_PARTNER: "accounting",
};

export function roleIcon(role: string): IconName {
  return ROLE_ICONS[role] ?? "users";
}

/** Two letters for a person or company: the first of each of the first two
 * words. */
export function initialsOf(name: string): string {
  const [first = "", second = ""] = name.split(/[^\p{L}\p{N}]+/u).filter(Boolean);
  return (second ? first.charAt(0) + second.charAt(0) : first.slice(0, 2)).toUpperCase();
}

/** Sentence-case fallback for a role this app does not know yet. */
function humanise(role: string): string {
  const words = role.toLowerCase().replace(/_/g, " ").trim();
  return words ? words.charAt(0).toUpperCase() + words.slice(1) : "Member";
}

export function roleLabel(role: string | null | undefined): string {
  if (!role) return "Member";
  return ROLE_OPTIONS.find((option) => option.value === role)?.label ?? humanise(role);
}

/** "[CODE] reason (409)" becomes "reason". */
function plainReason(message: string): string {
  return message
    .replace(/^\[[A-Z_]+\]\s*/, "")
    .replace(/\s*\(\d{3}\)\s*$/, "")
    .trim();
}

const GENERIC = "Something went wrong. Try again.";

/** What to tell a person when a team call fails. Never a code or a stack. */
export function teamErrorMessage(error: unknown): string {
  if (!(error instanceof ApiError)) return GENERIC;
  const reason = plainReason(error.message);
  if (/at least one owner/i.test(reason)) {
    return "A workspace must keep at least one owner. Make someone else an owner first.";
  }
  if (error.status === 409) return "This person's access changed. Reload and try again.";
  if (error.status === 403) return "Only a workspace owner can do that.";
  if (error.status === 400 && reason) {
    return reason.charAt(0).toUpperCase() + reason.slice(1) + (/[.!?]$/.test(reason) ? "" : ".");
  }
  return GENERIC;
}
