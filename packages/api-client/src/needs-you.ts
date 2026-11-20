//! Needs you and the suggestion lifecycle (AI-first surface, requirements 2.1 to
//! 2.10): the types of `reads/workflow/needs_you` and of the person-only command
//! `agent.suggestion.reject`. The calls themselves are on `financeV2Api`
//! (`reads.needsYou`, `agentSuggestionReject`). Money is a decimal string with
//! four digits, never a number.

import type {
  JsonValue,
  MoneyString,
  UuidString,
} from "./finance-v2.generated";
import type { RuleWords } from "./readable";

/** What kind of thing a row is. */
export type NeedKind =
  | "approval"
  | "work_item"
  | "chat_proposal"
  | "trigger_run"
  | "suggestion";

/** The existing command or route that decides a row of its kind, and the id it
 * takes: `workflow.approval.decide`, `payables.bill.decide`,
 * `copilot.proposal.approve`, `copilot.proposal.reject`,
 * `copilot.suggestion.accept` or `agent.suggestion.reject`. */
export interface NeedAction {
  via: string;
  id: string;
}

/** A record in the workspace by kind and id, the shape of a context reference.
 * `ai_action` is an AI write's approval; `bill` is a supplier bill. */
export interface NeedRecordRef {
  kind: string;
  id: UuidString | string;
}

/** Where the underlying record lives, by kind; the client maps it to a screen. */
export interface NeedOpen {
  href_kind: string;
  id: string | null;
}

/** What a person can do about a row from the list. */
export type NeedDecide =
  /** Approve or reject here, through the existing path for the kind. */
  | { kind: "inline"; approve: NeedAction; reject: NeedAction }
  /** Reject here. Approving is not on offer, and `why` says so. `ask_copilot`
   * opens Copilot with the row as context, where a person's own approval of a
   * new proposal runs through the gate; it is `null` when the person may not
   * see the AI write. */
  | {
      kind: "reject_only";
      why: string;
      reject: NeedAction;
      ask_copilot: NeedRecordRef | null;
    }
  /** The decision belongs to the record's own screen. */
  | { kind: "open_record"; href_kind: string; id: string | null }
  /** Nothing to decide from here, and why. */
  | { kind: "none"; why: string };

/** Why a row waits: `floor_rule`, `review_always`, `policy_hold`, `approval`,
 * `work_item`, `proposal`, `extraction_check`, `suggestion`, `failed` or
 * `expired`, with the words to show. */
export interface NeedWaiting {
  code: string;
  words: string;
}

export interface NeedItem {
  /** Unique across kinds: `approval:<id>`, `work_item:<id>`, `proposal:<id>`,
   * `trigger:<run id>` or `suggestion:<id>`. */
  key: string;
  kind: NeedKind;
  /** The id of the underlying record. */
  id: string;
  title: string;
  detail: string | null;
  /** A person's name, "Copilot in your chat", "Copilot, automatically (...)" or
   * "An automation". */
  who: string;
  created_at: string;
  expires_at: string | null;
  amount: MoneyString | null;
  currency: string | null;
  /** The stored readable change; parse it with `readableView`. */
  readable: JsonValue | null;
  rule: RuleWords | null;
  waiting_reason: NeedWaiting;
  decide: NeedDecide;
  open: NeedOpen | null;
  record: NeedRecordRef | null;
}

export interface NeedsYouPage {
  items: NeedItem[];
  next_cursor: string | null;
  /** Every item waiting for the caller, not only this page. */
  count: number;
}

/** `agent.suggestion.reject`: pass on a pending suggestion, once. */
export interface AgentSuggestionRejectInput {
  suggestion_id: UuidString;
}

/** `receipt.result` of `agent.suggestion.reject`. `already` is true when the
 * suggestion was rejected before this call, and then nothing was written. */
export interface AgentSuggestionRejectResult {
  suggestion_id: UuidString;
  status: "REJECTED";
  already: boolean;
}
