//! Decisions — the pending approvals and AI suggestions that wait on a person.
//!
//! One model for the Tasks page and Home's "Next decisions". Pure builders turn
//! wire rows into a `Decision` (who, what, when, amount, where the record
//! lives, and which actions are safe inline); the API helpers below run the
//! actions. Money is a string end to end: it is displayed with the workspace
//! base currency code and never parsed.

import { ApiError, requestJson, type CallOptions } from "@finops/api-client";
import { useMemo, useSyncExternalStore } from "react";

import { activeTenantId } from "../../lib/active-workspace";
import { displayMoney } from "../../lib/finance";
import { decideBill } from "../money-out/api";
import type { ApprovalRow } from "../payments/paymentsLib";
import {
  decideApproval,
  failureMessage,
  newAttemptKey,
  succeeded,
  type Member,
} from "../suite/api";
import {
  readableView,
  ruleWords,
  TRIGGER_RUN_TITLE,
  triggerFailureWords,
  triggerRunAttention,
  triggerStartedText,
  type ReadableView,
  type RuleWords,
  type Suggestion,
  type TriggerRun,
} from "@finops/api-client";

// ---------------------------------------------------------------------------
// model
// ---------------------------------------------------------------------------

/** Who can decide an approval from a list row.
 * - `bill`: `payables.bill.decide`, which also moves the bill forward.
 * - `workflow`: the generic `workflow.approval.decide`.
 * - `elsewhere`: the record's own screen owns the decision (a payment release,
 *   an expense claim, a purchase order). Deciding the bare approval here would
 *   leave that record out of step, so the row links to it instead. */
export type ApprovalDecider = "bill" | "workflow" | "elsewhere";

export interface DescribedField {
  label: string;
  /** One line, or several lines (for example the lines of a journal entry). */
  value: string | string[];
}

export interface Decision {
  /** Unique across kinds: `approval:<id>`, `suggestion:<id>` or `trigger:<id>`. */
  key: string;
  kind: "approval" | "suggestion" | "trigger";
  id: string;
  /** What is being asked, in words. */
  title: string;
  /** Why, when the record says so. */
  detail: string | null;
  /** Who asked, in words. */
  who: string;
  /** When, in words. */
  when: string | null;
  /** A money string, never parsed. */
  amount: string | null;
  /** The currency the record carries itself; null means the workspace base. */
  currency: string | null;
  /** Where the underlying record lives, when a route exists. */
  openHref: string | null;
  approval: { decider: ApprovalDecider; sourceId: string | null } | null;
  /** What an AI write changes, in words, when the server recorded it. */
  readable: ReadableView | null;
  /** The rule that held, allowed or refused it, in words. */
  rule: RuleWords | null;
  suggestion: { canAccept: boolean; fields: DescribedField[] } | null;
  /** An automatic AI run that needs a person: what happened to it.
   * - `awaiting`: it drafted a change that waits for review.
   * - `failed`: it stopped with an error.
   * - `expired`: its draft lapsed before anyone reviewed it. */
  trigger: { state: "awaiting" | "failed" | "expired" } | null;
}

// ---------------------------------------------------------------------------
// words
// ---------------------------------------------------------------------------

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

/** "3 days ago", "tomorrow", "in 2 hours". Falls back to nothing when the
 * timestamp is not a date. */
export function relativeWords(
  iso: string | null | undefined,
  now: number = Date.now(),
): string | null {
  if (!iso) return null;
  const at = new Date(iso).getTime();
  if (Number.isNaN(at)) return null;
  const diff = at - now;
  const abs = Math.abs(diff);
  const formatter = new Intl.RelativeTimeFormat("en", { numeric: "auto" });
  if (abs < MINUTE) return "just now";
  if (abs < HOUR) return formatter.format(Math.round(diff / MINUTE), "minute");
  if (abs < DAY) return formatter.format(Math.round(diff / HOUR), "hour");
  if (abs < 30 * DAY) return formatter.format(Math.round(diff / DAY), "day");
  return new Date(at).toLocaleDateString("en", { month: "short", day: "numeric", year: "numeric" });
}

/** An amount with its currency code in front. The code comes from the record
 * or the workspace preferences, never from a fixed symbol; until it is known
 * the bare amount is shown. */
export function formatAmount(
  amount: string | null | undefined,
  currency: string | null | undefined,
): string {
  const shown = displayMoney(amount);
  return currency ? `${currency} ${shown}` : shown;
}

function humanize(key: string): string {
  const words = key
    .replace(/([a-z])([A-Z])/g, "$1 $2")
    .replace(/[_-]+/g, " ")
    .trim()
    .toLowerCase();
  return words ? words.charAt(0).toUpperCase() + words.slice(1) : key;
}

const IDENTIFIER_KEY = /(^|_|-)(id|ids|uuid|version|nonce|digest)$|^aggregate|^expected_version$/i;
const MONEY_KEY = /amount|total|debit|credit|balance|price/i;
const MONEY_VALUE = /^-?\d+(\.\d+)?$/;

function scalar(key: string, value: unknown, currency: string | null): string | null {
  if (typeof value === "string") {
    const text = value.trim();
    if (!text) return null;
    return MONEY_KEY.test(key) && MONEY_VALUE.test(text) ? formatAmount(text, currency) : text;
  }
  if (typeof value === "number" || typeof value === "boolean") return String(value);
  return null;
}

/** The suggestion's own fields, for the confirmation: scalar values and the
 * lines of nested records, without identifiers. */
export function describePayload(
  payload: Record<string, unknown> | undefined,
  currency: string | null,
): DescribedField[] {
  const fields: DescribedField[] = [];
  for (const [key, value] of Object.entries(payload ?? {})) {
    if (IDENTIFIER_KEY.test(key)) continue;
    if (Array.isArray(value)) {
      const lines = value
        .map((item) => {
          if (item && typeof item === "object" && !Array.isArray(item)) {
            return Object.entries(item as Record<string, unknown>)
              .filter(([k]) => !IDENTIFIER_KEY.test(k))
              .map(([k, v]) => {
                const text = scalar(k, v, currency);
                return text ? `${humanize(k).replace(/ amount$/i, "")} ${text}` : null;
              })
              .filter((part): part is string => part !== null)
              .join(" · ");
          }
          return scalar(key, item, currency) ?? "";
        })
        .filter(Boolean);
      if (lines.length > 0) fields.push({ label: humanize(key), value: lines });
      continue;
    }
    const text = scalar(key, value, currency);
    if (text) fields.push({ label: humanize(key), value: text });
  }
  return fields;
}

// ---------------------------------------------------------------------------
// approvals
// ---------------------------------------------------------------------------

function approvalKind(a: Pick<ApprovalRow, "operation" | "source_kind">): {
  title: string;
  decider: ApprovalDecider;
} {
  const operation = a.operation;
  if (operation.startsWith("payments.") || a.source_kind === "payment_intents") {
    return { title: "Approve a payment", decider: "elsewhere" };
  }
  if (operation.startsWith("payables.bill.") || a.source_kind === "ap_bills") {
    return { title: "Approve a bill", decider: "bill" };
  }
  if (operation.startsWith("expenses.") || a.source_kind === "expense_claim") {
    return { title: "Approve an expense claim", decider: "elsewhere" };
  }
  if (operation.startsWith("procurement.")) {
    return { title: "Approve a purchase", decider: "elsewhere" };
  }
  if (operation === "close.period.reopen") {
    return { title: "Approve reopening a closed period", decider: "workflow" };
  }
  return { title: "Approve a change", decider: "workflow" };
}

function approvalHref(a: ApprovalRow, decider: ApprovalDecider): string | null {
  if (a.operation.startsWith("payments.") || a.source_kind === "payment_intents") {
    return a.source_id
      ? `/app/money/payments/approve?intent=${encodeURIComponent(a.source_id)}&approval=${encodeURIComponent(a.approval_id)}`
      : "/app/money/payments/queue";
  }
  if (decider === "bill") {
    return a.source_id ? `/app/money/bills/${encodeURIComponent(a.source_id)}` : "/app/money/bills";
  }
  if (a.operation.startsWith("expenses.") || a.source_kind === "expense_claim") {
    return "/app/tools/expense";
  }
  if (a.operation.startsWith("procurement.")) {
    // A purchase order's approval opens that order, where it is decided; any
    // other procurement approval opens the purchases list.
    return a.source_kind === "proc_purchase_orders" && a.source_id
      ? `/app/tools/purchases/${encodeURIComponent(a.source_id)}`
      : "/app/tools/purchases";
  }
  if (a.operation === "close.period.reopen") return "/app/tools/close";
  return null;
}

function previewText(preview: unknown): string | null {
  if (!preview || typeof preview !== "object" || Array.isArray(preview)) return null;
  const record = preview as Record<string, unknown>;
  for (const key of ["summary", "description", "memo", "title", "reason"]) {
    const value = record[key];
    if (typeof value === "string" && value.trim()) return value.trim();
  }
  return null;
}

function requesterWords(requester: unknown, members: readonly Member[]): string {
  if (!requester || typeof requester !== "object") return "Requested by a teammate";
  const record = requester as Record<string, unknown>;
  if (record["kind"] === "SERVICE_PRINCIPAL") return "Requested by an automation";
  const membershipId = typeof record["membership_id"] === "string" ? record["membership_id"] : null;
  const member = membershipId ? members.find((m) => m.membership_id === membershipId) : undefined;
  if (member?.is_you) return "Requested by you";
  if (member?.label?.trim()) return `Requested by ${member.label.trim()}`;
  return "Requested by a teammate";
}

export function approvalDecision(
  a: ApprovalRow,
  members: readonly Member[] = [],
  now: number = Date.now(),
): Decision {
  const { title, decider } = approvalKind(a);
  const expires = relativeWords(a.expires_at, now);
  const readable = readableView(a.readable ?? null);
  return {
    key: `approval:${a.approval_id}`,
    kind: "approval",
    id: a.approval_id,
    title,
    detail: readable?.headline ?? previewText(a.impact_preview),
    who: requesterWords(a.requester, members),
    when: expires
      ? a.expires_at && new Date(a.expires_at).getTime() < now
        ? `Expired ${expires}`
        : `Expires ${expires}`
      : null,
    amount: a.amount,
    currency: a.currency,
    openHref: approvalHref(a, decider),
    approval: { decider, sourceId: a.source_id },
    readable,
    rule: ruleWords(a.rule ?? null),
    suggestion: null,
    trigger: null,
  };
}

// ---------------------------------------------------------------------------
// suggestions
// ---------------------------------------------------------------------------

interface SuggestionMeta {
  title: string;
  href: string | null;
}

const SUGGESTION_META: Record<string, SuggestionMeta> = {
  journal_entry: { title: "Post a suggested journal entry", href: "/app/tools/journal" },
  journal_draft: { title: "Review a draft journal entry", href: "/app/tools/journal" },
  categorization: { title: "Review a suggested category", href: null },
  reconciliation: { title: "Match a bank transaction", href: "/app/money/bank" },
  automation: { title: "Review an automation run", href: "/app/tools/automations" },
  document: { title: "Check an extracted document", href: "/app/money/evidence" },
  invoice: { title: "Review an invoice", href: "/app/money/incoming" },
  bill: { title: "Approve a bill", href: "/app/money/bills" },
};

/** Only a journal entry can be accepted through the command path; the server
 * refuses every other suggestion type. */
const ACCEPTABLE = new Set(["journal_entry", "journal_draft"]);

function payloadString(payload: Record<string, unknown>, key: string): string | null {
  const value = payload[key];
  return typeof value === "string" && value.trim() ? value.trim() : null;
}

function suggestionHref(type: string, payload: Record<string, unknown>): string | null {
  const encode = encodeURIComponent;
  const journal = payloadString(payload, "journal_entry_id");
  if (journal) return `/app/tools/journal/${encode(journal)}`;
  const bill = payloadString(payload, "bill_id");
  if (bill) return `/app/money/bills/${encode(bill)}`;
  const invoice = payloadString(payload, "header_id") ?? payloadString(payload, "invoice_id");
  if (invoice) return `/app/money/invoices/${encode(invoice)}`;
  const evidence = payloadString(payload, "evidence_id") ?? payloadString(payload, "document_id");
  if (evidence) return `/app/money/evidence/${encode(evidence)}`;
  return SUGGESTION_META[type]?.href ?? null;
}

export function suggestionDecision(
  s: Suggestion,
  baseCurrency: string | null = null,
  index = 0,
  now: number = Date.now(),
): Decision {
  const type = s.suggestion_type.toLowerCase();
  const meta = SUGGESTION_META[type] ?? { title: "Review a suggestion", href: null };
  const payload = s.payload ?? {};
  const detail = payloadString(payload, "title") ?? payloadString(payload, "description");
  const created = relativeWords(s.created_at, now);
  const id = s.id ?? `unsaved-${index}`;
  return {
    key: `suggestion:${id}`,
    kind: "suggestion",
    id,
    title: meta.title,
    detail,
    who: "Suggested by your assistant",
    when: created ? `Suggested ${created}` : null,
    amount: s.proposed_amount ?? null,
    currency: baseCurrency,
    openHref: suggestionHref(type, payload),
    approval: null,
    readable: null,
    rule: null,
    trigger: null,
    suggestion: {
      canAccept: Boolean(s.id) && ACCEPTABLE.has(type),
      fields: describePayload(
        s.proposed_amount && !("amount" in payload)
          ? { ...payload, amount: s.proposed_amount }
          : payload,
        baseCurrency,
      ),
    },
  };
}

// ---------------------------------------------------------------------------
// automatic AI runs
// ---------------------------------------------------------------------------

/** The conversation the run lives in, where its draft is reviewed. */
function triggerHref(run: TriggerRun): string {
  return `/app/ask?conversation=${encodeURIComponent(run.conversation_id)}`;
}

/** An automatic run that needs a person, in words: a draft to review, a task
 * that failed, or a draft that expired unreviewed. Every other run (finished,
 * nothing to decide) is not a decision and gives `null`. */
export function triggerRunDecision(run: TriggerRun, now: number = Date.now()): Decision | null {
  const state = triggerRunAttention(run);
  if (!state) return null;
  const proposal = run.proposal;
  const base = {
    key: `trigger:${run.run_id}`,
    kind: "trigger" as const,
    id: run.run_id,
    title: TRIGGER_RUN_TITLE[state],
    who: triggerStartedText(run.kind),
    amount: null,
    currency: null,
    openHref: triggerHref(run),
    approval: null,
    readable: null,
    rule: null,
    suggestion: null,
    trigger: { state },
  };
  if (state === "awaiting") {
    const left = relativeWords(proposal?.expires_at, now);
    const started = relativeWords(run.created_at, now);
    return {
      ...base,
      detail: proposal?.headline ?? null,
      when: left
        ? proposal?.expires_at && new Date(proposal.expires_at).getTime() < now
          ? `Expired ${left}`
          : `Expires ${left}`
        : started
          ? `Started ${started}`
          : null,
    };
  }
  if (state === "failed") {
    const failed = relativeWords(run.updated_at, now);
    return {
      ...base,
      detail: triggerFailureWords(run.error_code),
      when: failed ? `Failed ${failed}` : null,
    };
  }
  const lapsed = relativeWords(proposal?.expires_at ?? run.updated_at, now);
  return {
    ...base,
    detail: proposal?.headline ?? null,
    when: lapsed ? `Expired ${lapsed}` : null,
  };
}

// ---------------------------------------------------------------------------
// writes
// ---------------------------------------------------------------------------

export const PERMISSION_TEXT =
  "You don’t have permission to decide this. Ask a workspace owner to decide it or to change your access.";

/** A readable sentence for a failed decision. Denials are shown in words, not
 * as an error code. */
export function decisionErrorText(error: unknown): string {
  if (error instanceof ApiError) {
    if (error.kind === "forbidden") return PERMISSION_TEXT;
    if (error.kind === "unauthenticated")
      return "Your session has ended. Sign in again to continue.";
    if (error.kind === "network")
      return "You appear to be offline. Check your connection and try again.";
    return error.message || "That did not go through. Nothing was changed.";
  }
  const message = error instanceof Error ? error.message.trim() : "";
  if (!message) return "That did not go through. Nothing was changed.";
  if (
    /^forbidden$|^denied$|^unauthori[sz]ed$|forbidden|not permitted|not allowed|missing[ _](capability|scope)|permission/i.test(
      message,
    )
  ) {
    return PERMISSION_TEXT;
  }
  return message;
}

export async function decideApprovalRow(
  decision: Decision,
  verdict: "APPROVE" | "REJECT",
  options: CallOptions = {},
): Promise<void> {
  const approval = decision.approval;
  if (!approval || approval.decider === "elsewhere") {
    throw new Error("This decision is made on its own page. Open it to continue.");
  }
  if (approval.decider === "bill") {
    if (!approval.sourceId) throw new Error("This bill could not be found. Open it to continue.");
    const result = await decideBill(
      approval.sourceId,
      verdict,
      null,
      newAttemptKey("tasks-bill-decide"),
      options,
    );
    if (!succeeded(result)) throw new Error(failureMessage(result));
    return;
  }
  await decideApproval(decision.id, verdict, null, options);
}

/** The gate's verdict for an accepted suggestion. */
interface GateResult {
  submitted?: boolean;
  authorization_denied?: boolean;
  status?: { success?: boolean; error_details?: string | null } | null;
}

/** `POST /api/v1/copilot/suggestions/{id}/accept`. HTTP 200 does not mean the
 * entry was posted: the gate can answer denied or not submitted. */
export async function acceptSuggestion(id: string, options: CallOptions = {}): Promise<void> {
  const result = await requestJson<GateResult>(
    `/api/v1/copilot/suggestions/${encodeURIComponent(id)}/accept`,
    { method: "POST" },
    options,
  );
  if (result.authorization_denied) throw new Error(PERMISSION_TEXT);
  if (!result.submitted || result.status?.success === false) {
    throw new Error(
      result.status?.error_details?.trim() ||
        "The entry was not posted. Nothing was changed in your books.",
    );
  }
}

// ---------------------------------------------------------------------------
// "Not now": hide for this browser session only. Suggestions have no reject
// endpoint, so declining one only removes it from the list until reload.
// ---------------------------------------------------------------------------

let hidden: ReadonlySet<string> = new Set();
const listeners = new Set<() => void>();

function scoped(key: string): string {
  return `${activeTenantId() ?? "default"}:${key}`;
}

export function hideDecision(key: string): void {
  hidden = new Set([...hidden, scoped(key)]);
  listeners.forEach((listener) => listener());
}

export function resetHiddenDecisions(): void {
  hidden = new Set();
  listeners.forEach((listener) => listener());
}

export function useHiddenDecisions(): (key: string) => boolean {
  const snapshot = useSyncExternalStore(
    (onChange) => {
      listeners.add(onChange);
      return () => listeners.delete(onChange);
    },
    () => hidden,
    () => hidden,
  );
  return useMemo(() => (key: string) => snapshot.has(scoped(key)), [snapshot]);
}
