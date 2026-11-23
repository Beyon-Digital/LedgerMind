//! Builders for the rows of the AI-first surface (Needs you, Done for you, Coming
//! up, the AI activity log and Autonomy), for the native tests. Plain objects
//! with the shape the server sends; each test overrides what it is about.

import type {
  AiActivityEntry,
  Autonomy,
  ComingUpItem,
  DoneForYouItem,
  NeedItem,
} from "@finops/api-client";

export const ME = "u-me";
export const ASHA = "u-asha";

export const hoursFromNow = (h: number) =>
  new Date(Date.now() + h * 3_600_000).toISOString();

export function needItem(over: Partial<NeedItem> = {}): NeedItem {
  return {
    key: "approval:a1",
    kind: "approval",
    id: "a1",
    title: "Approve reopening a closed period",
    detail: null,
    who: "Asha",
    created_at: hoursFromNow(-3),
    expires_at: hoursFromNow(20),
    amount: null,
    currency: null,
    readable: null,
    rule: null,
    waiting_reason: { code: "approval", words: "Waiting for your decision" },
    decide: {
      kind: "inline",
      approve: { via: "workflow.approval.decide", id: "a1" },
      reject: { via: "workflow.approval.decide", id: "a1" },
    },
    open: null,
    record: null,
    ...over,
  };
}

export function doneItem(over: Partial<DoneForYouItem> = {}): DoneForYouItem {
  return {
    approval_id: "d1",
    operation: "journal.post",
    amount: "1200.0000",
    currency: "INR",
    requested_at: hoursFromNow(-5),
    ran_at: hoursFromNow(-5),
    channel: "REST",
    channel_words: "a tool call over REST",
    readable: {
      version: 2,
      headline: "Post a journal of 1200.0000 INR dated 2026-11-18",
      amount: "1200.0000",
      currency: "INR",
      changes: [],
      accounts: { kind: "none", reason: "No ledger account is touched." },
      tax: { kind: "none", reason: "No tax is recorded on this journal." },
      lines: [],
      model_text: [],
      undo: "A person can undo it by posting a reversing journal.",
    },
    rule: {
      outcome_words: "Done on its own",
      rule_words: "Post journals up to 5000.0000 INR in an open period",
      text: "Done on its own: Post journals up to 5000.0000 INR in an open period",
    },
    state: "done",
    state_words: "Done",
    reviewed: null,
    undone: null,
    compensated: null,
    undo: {
      available: true,
      reason: null,
      words: "Undo",
      compensator: "journal.reverse",
      date_choice: true,
    },
    record: { kind: "journal", id: "j1" },
    ...over,
  };
}

export function comingItem(over: Partial<ComingUpItem> = {}): ComingUpItem {
  return {
    key: "payable_due:p1",
    kind: "payable_due",
    id: "p1",
    date: "2026-11-22",
    overdue: false,
    when_words: "In 2 days",
    title: "Bill VB-9 from Acme Supplies falls due",
    why: "Due on 22 Nov and still open.",
    amount: "450.0000",
    currency: "INR",
    open: { href_kind: "bill", id: "bill-9" },
    record: { kind: "bill", id: "bill-9" },
    offer: null,
    ...over,
  };
}

/** The autonomy read under "Review everything", for an owner who may change it. */
export function autonomyRead(over: Partial<Autonomy> = {}): Autonomy {
  return {
    preset: "review_everything",
    label: "Review everything",
    summary:
      "Nothing is done on its own: every change Copilot proposes waits for a person.",
    revision: 3,
    policy_set_id: "set-1",
    changed_by_name: "Asha Rao",
    changed_at: hoursFromNow(-48),
    cap: null,
    currency: null,
    base_currency: "INR",
    default_words: "Anything no rule covers waits for a person",
    rules: [],
    always_person: [
      "Releasing a payment always needs a person",
      "Marking a return filed always needs a person",
    ],
    never: [
      "Copilot can never change these settings",
      "Copilot can never decide an approval",
    ],
    can_change: true,
    who_can_change: "Only the company owner can change this",
    ...over,
  };
}

/** The autonomy read under "Routine on its own" with a cap. */
export function routineRead(
  cap = "5000.0000",
  over: Partial<Autonomy> = {},
): Autonomy {
  return autonomyRead({
    preset: "routine_on_its_own",
    label: "Routine on its own",
    summary: `Journals up to ${cap} INR dated in an open period are posted on their own. Writes into a period that is not open are refused. Everything else waits for a person.`,
    cap,
    currency: "INR",
    rules: [
      {
        rule_key: "routine_journal",
        effect: "ALLOW",
        words: `Post journals up to ${cap} INR in an open period`,
      },
    ],
    ...over,
  });
}

let entrySeq = 0;

/** One entry of the AI activity log: a governed write the policy let through. */
export function activityEntry(
  over: Partial<AiActivityEntry> = {},
): AiActivityEntry {
  entrySeq += 1;
  const id = `ent-${entrySeq}`;
  return {
    key: `approval:${id}`,
    kind: "approval",
    at: hoursFromNow(-entrySeq),
    approval_id: id,
    decision_id: null,
    audit_id: null,
    operation: "journal.post",
    operation_words: "Post a journal",
    headline: `Post a journal of 1200.0000 INR dated 2026-11-18 (${id})`,
    amount: "1200.0000",
    currency: "INR",
    channel: "REST",
    channel_words: "a tool call over REST",
    outcome: "done_on_its_own",
    outcome_words: "Done on its own",
    started_by: null,
    decided: null,
    readable: null,
    rule: {
      outcome_words: "Done on its own",
      rule_words: "Post journals up to 5000.0000 INR in an open period",
      text: "Done on its own: Post journals up to 5000.0000 INR in an open period",
    },
    grouped: false,
    note: null,
    record: { kind: "journal", id: `j-${id}` },
    ran_at: hoursFromNow(-entrySeq),
    reviewed: null,
    undone: null,
    compensated: null,
    undo: {
      available: true,
      reason: null,
      words: "Undo",
      compensator: "journal.reverse",
      date_choice: true,
    },
    ...over,
  };
}
