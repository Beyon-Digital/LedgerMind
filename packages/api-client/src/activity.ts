//! Done for you, undo and "Looks right" (AI-first surface, requirements 1.1 to
//! 1.8): the types of `reads/copilot/done_for_you` and of the two person-only
//! commands `agent.activity.undo` and `agent.activity.acknowledge`; and the AI
//! activity log (6.1 to 6.6), the types of `reads/copilot/ai_activity`. The
//! calls themselves are on `financeV2Api` (`agentActivityUndo`,
//! `agentActivityAcknowledge`, `reads.doneForYou`, `reads.aiActivity`). Money is
//! a decimal string with four digits, never a number.

import type {
  JsonValue,
  MoneyString,
  UuidString,
} from "./finance-v2.generated";
import type { RuleWords } from "./readable";

/** Where an item stands, from the records themselves. `undone` means a person's
 * Undo produced the compensating record; the three that say "separately" mean
 * the record was compensated outside Undo; `reviewed` means "Looks right". */
export type DoneForYouState =
  | "done"
  | "reviewed"
  | "undone"
  | "reversed_separately"
  | "discarded"
  | "dispute_resolved";

export interface DoneForYouPerson {
  user_id: UuidString;
  name: string;
}

export interface DoneForYouRecord {
  kind: "journal" | "document" | "open_item";
  id: UuidString;
}

/** Whether Undo is on offer, and when it is not, why in words. */
export interface DoneForYouUndo {
  available: boolean;
  /** `null` when available; else `no_compensator`, `compensated`,
   * `journal_carries_tax`, `document_not_a_draft` or `missing_capability`. */
  reason: string | null;
  words: string;
  /** The command Undo runs, when it is available. */
  compensator?: string;
  /** Whether the person may choose a date (a journal only). */
  date_choice?: boolean;
}

export interface DoneForYouAction {
  by: DoneForYouPerson | null;
  at: string | null;
}

export interface DoneForYouItem {
  approval_id: UuidString;
  operation: string;
  amount: MoneyString | null;
  currency: string | null;
  requested_at: string;
  ran_at: string | null;
  /** `REST`, `MCP` or `TRIGGER`. */
  channel: string;
  channel_words: string;
  /** The stored readable change; parse it with `readableView`. */
  readable: JsonValue | null;
  rule: RuleWords | null;
  state: DoneForYouState;
  state_words: string;
  reviewed: DoneForYouAction | null;
  undone: (DoneForYouAction & { record: DoneForYouRecord }) | null;
  compensated: (DoneForYouAction & { record: DoneForYouRecord }) | null;
  undo: DoneForYouUndo;
  /** The record the AI wrote, for the link. */
  record: DoneForYouRecord | null;
}

export interface DoneForYouPage {
  items: DoneForYouItem[];
  next_cursor: string | null;
  /** Visible items in the window that nobody has marked "Looks right". */
  unreviewed: number;
  window_days: number;
}

/** `agent.activity.undo`. `accounting_date` is for a journal only and must fall
 * in an open period; left out, the server uses the original's date when its
 * period is open, else today. Send a fresh idempotency key for each confirmed
 * attempt; a retry after a refused date uses a new one. */
export interface AgentActivityUndoInput {
  approval_id: UuidString;
  accounting_date?: string | null;
}

/** `receipt.result` of `agent.activity.undo`. `already` is true when the
 * record was compensated before this call (by anyone), and then nothing was
 * written. */
export interface AgentActivityUndoResult {
  approval_id: UuidString;
  already: boolean;
  state: DoneForYouState;
  state_words: string;
  by: UuidString | null;
  at: string | null;
  compensating_record: DoneForYouRecord;
}

export interface AgentActivityAcknowledgeInput {
  approval_id: UuidString;
}

/** `receipt.result` of `agent.activity.acknowledge`. `already` is true when
 * someone had already marked the item reviewed; `by` and `at` are the first
 * reviewer. */
export interface AgentActivityAcknowledgeResult {
  approval_id: UuidString;
  already: boolean;
  by: UuidString;
  at: string;
}

/** How an AI write attempt ended. `reversed_separately` also covers a draft
 * that was discarded and a dispute that was resolved outside Undo (the entry's
 * `outcome_words` says which); `expired` also covers a request its requester
 * withdrew ("Withdrawn"). */
export type AiActivityOutcome =
  | "done_on_its_own"
  | "undone"
  | "reversed_separately"
  | "approved"
  | "approved_not_run"
  | "held"
  | "rejected"
  | "expired"
  | "failed"
  | "refused"
  | "stopped_before_review"
  | "changed_without_review";

/** The `outcome` filter values, in the order a filter lists them. */
export const AI_ACTIVITY_OUTCOMES: readonly AiActivityOutcome[] = [
  "done_on_its_own",
  "undone",
  "reversed_separately",
  "approved",
  "approved_not_run",
  "held",
  "rejected",
  "expired",
  "failed",
  "refused",
  "stopped_before_review",
  "changed_without_review",
];

/** How an AI write reached the gate. */
export type AiActivityChannel = "CHAT" | "REST" | "MCP" | "TRIGGER";

/** The `channel` filter values. */
export const AI_ACTIVITY_CHANNELS: readonly AiActivityChannel[] = [
  "CHAT",
  "REST",
  "MCP",
  "TRIGGER",
];

/** `approval`: one governed AI write (the unit is the approval). `decision`:
 * a recorded refusal or stop that never produced an approval; identical
 * attempts share one decision, so `grouped` is true. `tool`: a mutation tool
 * that does not pass the gate, "Changed without review". */
export type AiActivityKind = "approval" | "decision" | "tool";

export interface AiActivityEntry {
  /** `approval:{id}`, `decision:{id}` or `tool:{id}`: stable across pages. */
  key: string;
  kind: AiActivityKind;
  at: string;
  approval_id: UuidString | null;
  decision_id: UuidString | null;
  audit_id: UuidString | null;
  operation: string;
  operation_words: string;
  /** The readable headline, or the operation in words; never raw JSON. A
   * private memory note never carries its text here. */
  headline: string;
  amount: MoneyString | null;
  currency: string | null;
  /** `null` for a tool call, which records no channel. */
  channel: AiActivityChannel | null;
  channel_words: string;
  outcome: AiActivityOutcome;
  /** "Approved by Mara Member", "Done on its own", "Held and waiting". */
  outcome_words: string;
  started_by: DoneForYouPerson | null;
  /** The person who approved or rejected it, and when. */
  decided: DoneForYouAction | null;
  /** The stored readable change; parse it with `readableView`. */
  readable: JsonValue | null;
  rule: RuleWords | null;
  grouped: boolean;
  /** "Identical attempts are shown once" or "Outcome not recorded". */
  note: string | null;
  /** The record the write produced, for the link. */
  record: DoneForYouRecord | null;
  ran_at: string | null;
  /** The same fields Done for you carries, for a write that ran on its own;
   * `null` on every other entry. A tool entry's `undo` says why Undo is not
   * available. */
  reviewed: DoneForYouAction | null;
  undone: (DoneForYouAction & { record: DoneForYouRecord }) | null;
  compensated: (DoneForYouAction & { record: DoneForYouRecord }) | null;
  undo: DoneForYouUndo | null;
}

export interface AiActivityPage {
  items: AiActivityEntry[];
  /** Present whenever more may follow. A page can be short while it is: a
   * filter that matches rarely scans a stretch of history per call. Follow it
   * until it is `null`. */
  next_cursor: string | null;
}

/** Filters of `reads.aiActivity`; `from` and `to` are `YYYY-MM-DD` days, both
 * inclusive. */
export type AiActivityParams = {
  outcome?: AiActivityOutcome;
  channel?: AiActivityChannel;
  from?: string;
  to?: string;
  limit?: number;
  cursor?: string;
};
