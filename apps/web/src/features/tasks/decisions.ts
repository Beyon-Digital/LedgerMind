//! Needs you: the words and the writes behind a row.
//!
//! The server decides what waits for a person and how it can be decided
//! (`reads/workflow/needs_you`); this module turns a row into words and runs the
//! deciding path the row names. Money is a string end to end: it is displayed
//! with the currency code the record carries and never parsed.

import {
  ApiError,
  financeV2Api,
  requestJson,
  type CallOptions,
  type NeedAction,
  type NeedItem,
} from "@finops/api-client";

import { displayMoney } from "../../lib/finance";
import { copilotApi } from "../../lib/copilot-api";
import { decideBill } from "../money-out/api";
import { decideApproval, failureMessage, newAttemptKey, succeeded } from "../suite/api";

export type Verdict = "APPROVE" | "REJECT";

export interface DescribedField {
  label: string;
  /** One line, or several lines (for example the lines of a journal entry). */
  value: string | string[];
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

/** The deciding path of one action a row names. The server names the path
 * (`via`); a path this client does not know is never guessed at. */
async function runAction(
  action: NeedAction,
  verdict: Verdict,
  options: CallOptions,
): Promise<void> {
  switch (action.via) {
    case "workflow.approval.decide":
      await decideApproval(action.id, verdict, null, options);
      return;
    case "payables.bill.decide": {
      const result = await decideBill(
        action.id,
        verdict,
        null,
        newAttemptKey("tasks-bill-decide"),
        options,
      );
      if (!succeeded(result)) throw new Error(failureMessage(result));
      return;
    }
    case "copilot.proposal.approve":
      await copilotApi.approveProposal(action.id, options);
      return;
    case "copilot.proposal.reject":
      await copilotApi.rejectProposal(action.id, options);
      return;
    case "copilot.suggestion.accept":
      await acceptSuggestion(action.id, options);
      return;
    case "agent.suggestion.reject": {
      const result = await financeV2Api.agentSuggestionReject(
        { suggestion_id: action.id },
        newAttemptKey("tasks-suggestion-reject"),
        options,
      );
      if (!succeeded(result)) throw new Error(failureMessage(result));
      return;
    }
    default:
      throw new Error("This decision is made on its own page. Open it to continue.");
  }
}

/** Approve or reject a row from the list, through the path the server named.
 * A held AI approval has no approve: the server offers only its reject. */
export async function decideNeed(
  item: NeedItem,
  verdict: Verdict,
  options: CallOptions = {},
): Promise<void> {
  const decide = item.decide;
  if (decide.kind === "inline") {
    return runAction(verdict === "APPROVE" ? decide.approve : decide.reject, verdict, options);
  }
  if (decide.kind === "reject_only" && verdict === "REJECT") {
    return runAction(decide.reject, verdict, options);
  }
  throw new Error("This decision is made on its own page. Open it to continue.");
}
