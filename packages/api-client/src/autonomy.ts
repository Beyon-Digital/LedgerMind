//! Autonomy and Coming up (AI-first surface, requirements 4.1 to 4.5 and 5.1 to
//! 5.6): the types of `reads/workflow/autonomy`, of the person-only command
//! `workflow.policy.apply_preset` and of `reads/reporting/coming_up`. The calls
//! themselves are on `financeV2Api` (`workflowPolicyApplyPreset`,
//! `reads.autonomy`, `reads.comingUp`). Money is a decimal string with four
//! digits, never a number, and a cap travels as text.

import type { MoneyString, UuidString } from "./finance-v2.generated";
import type { NeedOpen, NeedRecordRef } from "./needs-you";

/** Which preset the active policy set is. A set is "review_everything" or
 * "routine_on_its_own" only when it is exactly what that preset builds;
 * anything else is "custom" and read-only. */
export type AutonomyPreset =
  | "review_everything"
  | "routine_on_its_own"
  | "custom";

/** A preset a person can apply (a custom set has no editor). */
export type AppliablePreset = Exclude<AutonomyPreset, "custom">;

export interface AutonomyRule {
  rule_key: string;
  effect: "ALLOW" | "DENY" | "REQUIRE_APPROVAL";
  /** The rule in words, with any cap through `format_money`. */
  words: string;
}

/** `reads/workflow/autonomy`: what the workspace lets the AI do on its own. */
export interface Autonomy {
  preset: AutonomyPreset;
  label: string;
  /** What the AI may do on its own, in one sentence. */
  summary: string;
  /** The active set's revision, 0 when none is active. It is the
   * `expected_policy_revision` the next apply must send. */
  revision: number;
  policy_set_id: UuidString | null;
  /** The author and creation time of the active revision. */
  changed_by_name: string | null;
  changed_at: string | null;
  /** Present only for "routine_on_its_own": the cap as a four-digit string. */
  cap: MoneyString | null;
  currency: string | null;
  /** The workspace base currency, the only one a cap may be in. */
  base_currency: string;
  /** What a change no rule covers does. */
  default_words: string;
  rules: AutonomyRule[];
  /** What always needs a person, whatever the policy says. */
  always_person: string[];
  /** What the AI can never do. */
  never: string[];
  /** Whether the caller may apply a preset. */
  can_change: boolean;
  who_can_change: string;
}

/** `workflow.policy.apply_preset`. `cap` and `currency` are for
 * "routine_on_its_own" only: a positive amount with at most four decimals, as
 * text, in the base currency. `expected_policy_revision` is required: a missing
 * or stale one is refused (`VERSION_CONFLICT`) and nothing changes. */
export interface ApplyPresetInput {
  preset: AppliablePreset;
  cap?: string;
  currency?: string;
  expected_policy_revision: number;
}

/** `receipt.result` of `workflow.policy.apply_preset`. */
export interface ApplyPresetResult {
  policy_set_id: UuidString;
  revision: number;
  policy_revision: string;
  preset: AppliablePreset;
  /** The canonical cap (four decimals), for "routine_on_its_own". */
  cap?: MoneyString;
  currency?: string;
}

/** The kinds of dated thing in Coming up. */
export const COMING_UP_KINDS = [
  "receivable_due",
  "payable_due",
  "approval_expiring",
  "proposal_expiring",
  "period_end",
  "expected_supplier_bill",
  "expected_bank_statement",
] as const;

export type ComingUpKind = (typeof COMING_UP_KINDS)[number];

export interface ComingUpItem {
  /** `{kind}:{id}`, unique across kinds. */
  key: string;
  kind: ComingUpKind;
  /** The record's id (a party or bank account for an expected document). */
  id: string;
  /** The workspace's local date, `YYYY-MM-DD`. */
  date: string;
  /** Dated before today; say "Overdue" in words, never by colour alone. */
  overdue: boolean;
  /** When, in words: "Overdue by 3 days", "Today", "In 5 days". */
  when_words: string;
  title: string;
  /** Why it is here, in one sentence. */
  why: string;
  amount: MoneyString | null;
  currency: string | null;
  open: NeedOpen | null;
  /** The record "Ask Copilot" can be opened on. */
  record: NeedRecordRef | null;
  /** `hand_copilot_document` for an expected document. */
  offer: "hand_copilot_document" | null;
}

/** `reads/reporting/coming_up`: dated things ahead, ordered by date, kind and id. */
export interface ComingUpPage {
  today: string;
  days: number;
  timezone: string;
  count: number;
  items: ComingUpItem[];
}
