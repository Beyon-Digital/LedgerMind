import { ApiError, type TriggerRun } from "@finops/api-client";
import { describe, expect, it } from "vitest";

import {
  approvalDecision,
  decisionErrorText,
  describePayload,
  formatAmount,
  PERMISSION_TEXT,
  relativeWords,
  suggestionDecision,
  triggerRunDecision,
} from "./decisions";

const NOW = Date.parse("2026-11-18T12:00:00Z");

describe("relativeWords", () => {
  it("speaks in words, past and future", () => {
    expect(relativeWords("2026-11-15T12:00:00Z", NOW)).toBe("3 days ago");
    expect(relativeWords("2026-11-19T12:00:00Z", NOW)).toBe("tomorrow");
    expect(relativeWords("2026-11-18T09:00:00Z", NOW)).toBe("3 hours ago");
    expect(relativeWords("2026-11-18T11:59:50Z", NOW)).toBe("just now");
  });
  it("returns nothing for a missing or invalid date", () => {
    expect(relativeWords(null, NOW)).toBeNull();
    expect(relativeWords("not a date", NOW)).toBeNull();
  });
});

describe("formatAmount", () => {
  it("puts the currency code in front and never a symbol", () => {
    expect(formatAmount("12500.0000", "INR")).toBe("INR 12500.0000");
    expect(formatAmount("12500.0000", null)).toBe("12500.0000");
    expect(formatAmount("12,500", "USD")).toBe("USD —");
  });
});

describe("describePayload", () => {
  it("hides identifiers and nested objects, and prefixes money with the currency", () => {
    const fields = describePayload(
      {
        memo: "Rent",
        total_amount: "10.5000",
        bank_transaction_id: "x",
        meta: { a: 1 },
        expected_version: 2,
      },
      "EUR",
    );
    expect(fields).toEqual([
      { label: "Memo", value: "Rent" },
      { label: "Total amount", value: "EUR 10.5000" },
    ]);
  });
});

describe("suggestionDecision", () => {
  it("only offers Accept for journal entries with an id, and finds the record", () => {
    const journal = suggestionDecision(
      {
        id: "s1",
        suggestion_type: "JOURNAL_ENTRY",
        status: "PENDING",
        payload: { journal_entry_id: "j1" },
      },
      "INR",
      0,
      NOW,
    );
    expect(journal.suggestion?.canAccept).toBe(true);
    expect(journal.openHref).toBe("/app/tools/journal/j1");
    const category = suggestionDecision(
      { id: "s2", suggestion_type: "CATEGORIZATION", status: "PENDING" },
      "INR",
    );
    expect(category.suggestion?.canAccept).toBe(false);
    expect(category.openHref).toBeNull();
  });
});

describe("approvalDecision", () => {
  const base = {
    approval_id: "a1",
    operation: "close.period.reopen",
    bound_digest: "d",
    source_kind: null,
    source_id: null,
    amount: null,
    currency: null,
    beneficiary_id: null,
    beneficiary_revision: null,
    approver_spec: {},
    expires_at: "2026-11-19T12:00:00Z",
    impact_preview: { summary: "Reopen October" },
    requester: { kind: "USER", id: "u", membership_id: "m1" },
    state: "REQUESTED",
    decided_at: null,
    decision_reason: null,
    row_version: 1,
  };
  const member = {
    membership_id: "m1",
    user_id: "u",
    role: "OWNER",
    granted_scopes: [],
    version: 1,
    label: null,
    is_you: true,
    created_at: "",
  };

  it("names the requester, the expiry and the reason in words", () => {
    const decision = approvalDecision(base, [member], NOW);
    expect(decision.who).toBe("Requested by you");
    expect(decision.when).toBe("Expires tomorrow");
    expect(decision.detail).toBe("Reopen October");
    expect(decision.approval?.decider).toBe("workflow");
  });
  it("carries the readable change and the rule in words when the server recorded them", () => {
    const decision = approvalDecision(
      {
        ...base,
        readable: {
          version: 2,
          headline: "Draft invoice for Acme Ltd",
          amount: "236.0000",
          currency: "INR",
          changes: [],
          accounts: { kind: "none", reason: "No ledger entry until a person issues it." },
          tax: { kind: "none", reason: "No tax is recorded." },
          lines: [],
          model_text: [],
          undo: "A person can discard the draft.",
        },
        rule: {
          outcome_words: "Held",
          rule_words: "this kind of change always needs a person",
          text: "Held: this kind of change always needs a person",
        },
      },
      [],
      NOW,
    );
    expect(decision.detail).toBe("Draft invoice for Acme Ltd");
    expect(decision.readable?.amount).toBe("236.0000");
    expect(decision.rule?.text).toBe("Held: this kind of change always needs a person");
  });
  it("has no readable change or rule for an approval the server did not annotate", () => {
    const decision = approvalDecision({ ...base, readable: null, rule: null }, [], NOW);
    expect(decision.readable).toBeNull();
    expect(decision.rule).toBeNull();
    expect(approvalDecision(base, [], NOW).readable).toBeNull();
  });
  it("sends a purchase order's approval to that order, where it is decided", () => {
    const decision = approvalDecision(
      {
        ...base,
        operation: "procurement.po.decide",
        source_kind: "proc_purchase_orders",
        source_id: "po-1",
      },
      [],
      NOW,
    );
    expect(decision.title).toBe("Approve a purchase");
    expect(decision.openHref).toBe("/app/tools/purchases/po-1");
  });
  it("sends any other procurement approval to the purchases list", () => {
    const decision = approvalDecision(
      {
        ...base,
        operation: "procurement.receipt.decide_tolerance",
        source_kind: "proc_receipts",
        source_id: "r-1",
      },
      [],
      NOW,
    );
    expect(decision.openHref).toBe("/app/tools/purchases");
  });
  it("never shows an operation identifier", () => {
    const decision = approvalDecision({ ...base, operation: "projects.wip.recognize" }, [], NOW);
    expect(decision.title).toBe("Approve a change");
    expect(decision.who).toBe("Requested by a teammate");
  });
});

describe("triggerRunDecision", () => {
  const run = (over: Partial<TriggerRun>): TriggerRun => ({
    run_id: "r1",
    conversation_id: "c1",
    kind: "DOCUMENT_REGISTERED",
    status: "completed",
    created_at: "2026-11-18T10:00:00Z",
    updated_at: "2026-11-18T11:00:00Z",
    error_code: null,
    proposal: null,
    ...over,
  });
  const proposal = (over: Partial<NonNullable<TriggerRun["proposal"]>>) => ({
    id: "p1",
    status: "pending",
    headline: "Draft a bill for Acme",
    expires_at: "2026-11-18T17:00:00Z",
    ...over,
  });

  it("maps a draft waiting for review, with the time left and the conversation to open", () => {
    const decision = triggerRunDecision(
      run({ status: "awaiting_approval", proposal: proposal({}) }),
      NOW,
    );
    expect(decision).toMatchObject({
      key: "trigger:r1",
      kind: "trigger",
      id: "r1",
      title: "Review what the AI drafted",
      detail: "Draft a bill for Acme",
      who: "Started automatically: supplier bill uploaded",
      when: "Expires in 5 hours",
      openHref: "/app/ask?conversation=c1",
      trigger: { state: "awaiting" },
      approval: null,
      suggestion: null,
      amount: null,
    });
  });

  it("says a draft past its time has expired, and falls back to when the run started", () => {
    expect(
      triggerRunDecision(
        run({
          status: "awaiting_approval",
          proposal: proposal({ expires_at: "2026-11-18T09:00:00Z" }),
        }),
        NOW,
      )?.when,
    ).toBe("Expired 3 hours ago");
    expect(
      triggerRunDecision(
        run({ status: "awaiting_approval", proposal: proposal({ expires_at: null }) }),
        NOW,
      )?.when,
    ).toBe("Started 2 hours ago");
  });

  it("maps a failed run to its error in plain words, never the code", () => {
    const decision = triggerRunDecision(
      run({ status: "failed", kind: "DAILY_SWEEP", error_code: "budget_exceeded" }),
      NOW,
    );
    expect(decision).toMatchObject({
      title: "An automatic AI task failed",
      detail: "The task used up its allowance before it finished.",
      who: "Started automatically: daily review",
      when: "Failed 1 hour ago",
      trigger: { state: "failed" },
      openHref: "/app/ask?conversation=c1",
    });
    expect(triggerRunDecision(run({ status: "failed", error_code: "internal" }), NOW)?.detail).toBe(
      "Something went wrong. Open the conversation to see what finished before you try again.",
    );
    expect(JSON.stringify(decision)).not.toContain("budget_exceeded");
  });

  it("maps a completed run whose draft expired, and nothing else that completed", () => {
    const expired = triggerRunDecision(
      run({
        status: "completed",
        proposal: proposal({ status: "expired", expires_at: "2026-11-18T08:00:00Z" }),
      }),
      NOW,
    );
    expect(expired).toMatchObject({
      title: "An AI draft expired unreviewed",
      detail: "Draft a bill for Acme",
      when: "Expired 4 hours ago",
      trigger: { state: "expired" },
    });
    // Reviewed, rejected, or never drafted: nothing waits on a person.
    expect(triggerRunDecision(run({ status: "completed" }), NOW)).toBeNull();
    expect(
      triggerRunDecision(
        run({ status: "completed", proposal: proposal({ status: "approved" }) }),
        NOW,
      ),
    ).toBeNull();
    // A run still working, or cancelled, is not a decision either.
    expect(triggerRunDecision(run({ status: "running" }), NOW)).toBeNull();
    expect(triggerRunDecision(run({ status: "cancelled" }), NOW)).toBeNull();
    // A parked run with no pending proposal (already decided) is not one to review.
    expect(
      triggerRunDecision(
        run({ status: "awaiting_approval", proposal: proposal({ status: "approved" }) }),
        NOW,
      ),
    ).toBeNull();
  });

  it("encodes the conversation id in the link", () => {
    expect(
      triggerRunDecision(run({ status: "failed", conversation_id: "a b/c" }), NOW)?.openHref,
    ).toBe("/app/ask?conversation=a%20b%2Fc");
  });
});

describe("decisionErrorText", () => {
  it("turns denials into words", () => {
    expect(decisionErrorText(new Error("FORBIDDEN"))).toBe(PERMISSION_TEXT);
    expect(decisionErrorText(new ApiError(403, "forbidden", "nope"))).toBe(PERMISSION_TEXT);
    expect(decisionErrorText(new Error("Period is closed"))).toBe("Period is closed");
  });
});
