import { ApiError } from "@finops/api-client";
import { describe, expect, it } from "vitest";

import {
  approvalDecision,
  decisionErrorText,
  describePayload,
  formatAmount,
  PERMISSION_TEXT,
  relativeWords,
  suggestionDecision,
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
  it("never shows an operation identifier", () => {
    const decision = approvalDecision({ ...base, operation: "projects.wip.recognize" }, [], NOW);
    expect(decision.title).toBe("Approve a change");
    expect(decision.who).toBe("Requested by a teammate");
  });
});

describe("decisionErrorText", () => {
  it("turns denials into words", () => {
    expect(decisionErrorText(new Error("FORBIDDEN"))).toBe(PERMISSION_TEXT);
    expect(decisionErrorText(new ApiError(403, "forbidden", "nope"))).toBe(PERMISSION_TEXT);
    expect(decisionErrorText(new Error("Period is closed"))).toBe("Period is closed");
  });
});
