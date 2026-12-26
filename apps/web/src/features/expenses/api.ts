//! Expenses: the claims list read, the review commands and employee creation.
//!
//! The generated client's expense INPUT types are wrong (typed as payables
//! specs), so every payload here is flat and built by hand. Money stays a
//! string end to end. Commands answer HTTP 200 even when denied: success is
//! only a SUCCEEDED receipt. Contract: docs/finance-os/contracts/v1/usable-core-endpoints.md.

import {
  financeV2Api,
  requestJson,
  unwrapV2Read,
  type CallOptions,
  type ExecutionResult,
  type JsonRecord,
  type SortParams,
} from "@finops/api-client";

import { suiteKeys, type Page, type PartySummary, searchParties } from "../suite/api";
import { cancelClaim, moneyOutReads, submissionKey, submitClaim } from "../money-out/api";

export type ClaimLifecycle =
  | "DRAFT"
  | "SUBMITTED"
  | "APPROVED"
  | "REJECTED"
  | "POSTED"
  | "VOIDED"
  | "CANCELLED"
  | "DUPLICATE";

export interface ClaimRow {
  claim_id: string;
  employee_party_id: string;
  employee_name: string | null;
  claim_reference: string;
  report_date: string;
  currency: string;
  lifecycle: ClaimLifecycle;
  duplicate_state: string;
  personal_total: string;
  card_total: string;
  mileage_total: string;
  line_count: number;
  approval_id: string | null;
  planned_accounting_date: string | null;
  row_version: number;
  created_at: string | null;
}

export const expenseKeys = {
  claims: () => [...suiteKeys.root(), "expense-claims"] as const,
  claimList: (filter: { lifecycle: string; employeePartyId: string }) =>
    [...expenseKeys.claims(), "list", filter.lifecycle, filter.employeePartyId] as const,
};

export const LIFECYCLE_LABELS: Record<ClaimLifecycle, string> = {
  DRAFT: "Draft",
  SUBMITTED: "Submitted",
  APPROVED: "Approved",
  REJECTED: "Rejected",
  POSTED: "Posted",
  VOIDED: "Voided",
  CANCELLED: "Cancelled",
  DUPLICATE: "Duplicate",
};

/** `reads/expenses/list_claims`: newest first, keyset paged. */
export async function listClaims(
  params: {
    lifecycle?: string;
    employee_party_id?: string;
    limit?: number;
    cursor?: string | null;
  } & SortParams,
  options: CallOptions = {},
): Promise<Page<ClaimRow>> {
  const entries = Object.entries(params).filter(
    ([, value]) => value !== undefined && value !== null && value !== "",
  );
  const qs = entries.length
    ? `?${new URLSearchParams(entries.map(([key, value]) => [key, String(value)])).toString()}`
    : "";
  const page = unwrapV2Read<Partial<Page<ClaimRow>>>(
    await requestJson<unknown>(`/api/v2/finance/reads/expenses/list_claims${qs}`, {}, options),
  );
  return { items: page.items ?? [], next_cursor: page.next_cursor ?? null };
}

/** True when a money string is zero, by inspecting the text (never parsed). */
export function isZeroMoney(value: string | null | undefined): boolean {
  return /^[-+]?0*(\.0*)?$/.test((value ?? "").trim());
}

// ---------------------------------------------------------------------------
// employees
// ---------------------------------------------------------------------------

export interface EmployeeOption {
  id: string;
  label: string;
  detail?: string;
}

function toEmployee(party: PartySummary): EmployeeOption {
  return { id: party.party_id, label: party.display_name, detail: party.email ?? undefined };
}

/** Employees are PAYEE-role parties. */
export async function searchEmployees(
  query: string,
  options: CallOptions = {},
): Promise<EmployeeOption[]> {
  const page = await searchParties({ role: "PAYEE", q: query || undefined, limit: 25 }, options);
  return page.items.map(toEmployee);
}

/** `commercial.party.create` with the PAYEE role. Every list key must be present. */
export async function createEmployee(
  input: { display_name: string; email?: string | null },
  attemptKey: string,
  options: CallOptions = {},
): Promise<ExecutionResult> {
  const payload: JsonRecord = {
    display_name: input.display_name,
    party_kind: "PERSON",
    external_ref: null,
    notes: "",
    roles: ["PAYEE"],
    addresses: [],
    channels: input.email
      ? [
          {
            channel_key: "primary-email",
            channel: "EMAIL",
            channel_value: input.email,
            is_primary: true,
          },
        ]
      : [],
    tax_identities: [],
  };
  return financeV2Api.commandWithRecovery("commercial.party.create", payload, attemptKey, options);
}

// ---------------------------------------------------------------------------
// review commands
// ---------------------------------------------------------------------------

export type ReviewAction = "submit" | "approve" | "reject" | "post" | "cancel";

/** What a review command produced, in words fit for the screen. */
export type ActionOutcome = { kind: "ok" } | { kind: "denied" | "failed"; message: string };

export const POLICY_DENIED_MESSAGE = "Your approval rules didn't allow this claim to be submitted.";

const DEFAULT_DENIED: Record<ReviewAction, string> = {
  submit: POLICY_DENIED_MESSAGE,
  approve: "You don't have permission to approve this claim.",
  reject: "You don't have permission to reject this claim.",
  post: "You don't have permission to post this claim.",
  cancel: "You don't have permission to cancel this claim.",
};

/** Read the verdict off a receipt. Only SUCCEEDED is a success. */
export function outcomeOf(
  action: ReviewAction,
  result: ExecutionResult | null | undefined,
): ActionOutcome {
  const receipt = result?.receipt;
  if (receipt?.state === "SUCCEEDED") return { kind: "ok" };
  if (receipt?.state === "DENIED") {
    // A policy denial on submit has one fixed, plain message.
    return {
      kind: "denied",
      message:
        action === "submit"
          ? POLICY_DENIED_MESSAGE
          : (receipt.error_reason ?? DEFAULT_DENIED[action]),
    };
  }
  return {
    kind: "failed",
    message:
      receipt?.error_reason ??
      "The change did not complete. Nothing was recorded, so it is safe to try again.",
  };
}

export function newReviewKey(action: ReviewAction, claimId: string): string {
  return submissionKey(`expenses.claim.${action}`, { claimId });
}

/** `expenses.claim.submit` against the default policy set (created on first use). */
export function submitForReview(
  claim: Pick<ClaimRow, "claim_id" | "report_date">,
  key: string,
  options: CallOptions = {},
): Promise<ExecutionResult> {
  return submitClaim(claim.claim_id, "default", claim.report_date.slice(0, 10), key, options);
}

/** `expenses.claim.decide`. */
export function decideClaim(
  claimId: string,
  decision: "APPROVE" | "REJECT",
  reason: string | null,
  key: string,
  options: CallOptions = {},
): Promise<ExecutionResult> {
  const payload: JsonRecord = { claim_id: claimId, decision };
  if (reason) payload.reason = reason;
  return financeV2Api.commandWithRecovery("expenses.claim.decide", payload, key, options);
}

/** `expenses.claim.cancel`. */
export function cancelClaimWithReason(
  claimId: string,
  reason: string,
  key: string,
  options: CallOptions = {},
): Promise<ExecutionResult> {
  return cancelClaim(claimId, reason, key, options);
}

/** `expenses.claim.post`. The expected version is the row_version of the
 * claim's bound document header, read just before posting. */
export async function postApprovedClaim(
  claim: Pick<ClaimRow, "claim_id" | "planned_accounting_date" | "report_date">,
  bookId: string,
  key: string,
  options: CallOptions = {},
): Promise<ExecutionResult> {
  const full = await moneyOutReads.getClaim(claim.claim_id, options);
  const headerId = full.employee_header_id ?? full.card_header_id;
  if (!headerId) {
    throw new Error("This claim has no document to post yet. Reload and try again.");
  }
  const header = await moneyOutReads.getCommercialHeader(headerId, options);
  const version = header?.row_version;
  if (typeof version !== "number") {
    throw new Error("Couldn't read the claim's document. Reload and try again.");
  }
  const payload: JsonRecord = {
    claim_id: claim.claim_id,
    book_id: bookId,
    accounting_date: (claim.planned_accounting_date ?? claim.report_date).slice(0, 10),
    expected_version: version,
  };
  return financeV2Api.commandWithRecovery("expenses.claim.post", payload, key, options);
}
