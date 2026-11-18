//! Words for team roles and team-call errors. Kept apart from the panel so the
//! Access card and the join page speak the same language.

import { ApiError } from "@finops/api-client";

export const ROLE_OPTIONS = [
  {
    value: "COMPANY_OWNER",
    label: "Owner",
    description: "Full access, including people, settings and approvals.",
  },
  {
    value: "FINANCE_MANAGER",
    label: "Finance manager",
    description: "Records, approves and reports on the books, including tax.",
  },
  {
    value: "DATA_ENTRY",
    label: "Data entry",
    description: "Records transactions and uploads documents. Cannot approve or see tax.",
  },
  {
    value: "EXTERNAL_AUDITOR",
    label: "Auditor",
    description: "Read-only access to the books, tax and documents.",
  },
  {
    value: "CA_PARTNER",
    label: "Accountant (CA)",
    description: "Reads the books and tax, and can upload documents.",
  },
] as const;

/** Sentence-case fallback for a role this app does not know yet. */
function humanise(role: string): string {
  const words = role.toLowerCase().replace(/_/g, " ").trim();
  return words ? words.charAt(0).toUpperCase() + words.slice(1) : "Member";
}

export function roleLabel(role: string | null | undefined): string {
  if (!role) return "Member";
  return ROLE_OPTIONS.find((option) => option.value === role)?.label ?? humanise(role);
}

export function roleDescription(role: string): string {
  return ROLE_OPTIONS.find((option) => option.value === role)?.description ?? "";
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
