//! Done for you, undo and "Looks right" (AI-first surface, requirements 1.1 to
//! 1.8): the types of `reads/copilot/done_for_you` and of the two person-only
//! commands `agent.activity.undo` and `agent.activity.acknowledge`. The calls
//! themselves are on `financeV2Api` (`agentActivityUndo`,
//! `agentActivityAcknowledge`, `reads.doneForYou`). Money is a decimal string
//! with four digits, never a number.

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
