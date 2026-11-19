import { describe, expect, it } from "vitest";

import type { JsonRecord } from "./finance-v2";
import {
  approvalWords,
  readableChangeV2,
  readableView,
  ruleWords,
} from "./readable";

const journal = {
  version: 2,
  headline: "Post a journal of 25.0000 USD dated 2026-06-15",
  amount: "25.0000",
  currency: "USD",
  changes: [
    {
      subject: "1400 Tax receivable",
      field: "Balance (debits less credits)",
      before: "0.0000",
      after: "25.0000",
    },
  ],
  accounts: {
    kind: "touched",
    lines: [
      {
        number: "1400",
        name: "Tax receivable",
        debit: "25.0000",
        credit: "0.0000",
        tax_role: "TAX_RECEIVABLE",
      },
      {
        number: "4000",
        name: "Revenue",
        debit: "0.0000",
        credit: "25.0000",
        tax_role: null,
      },
    ],
    total_debit: "25.0000",
    total_credit: "25.0000",
    more: null,
  },
  tax: { kind: "none", reason: "No tax is recorded on this journal." },
  lines: [],
  model_text: [{ label: "Description", text: "copilot gate journal" }],
  undo: "A person can undo it by posting a reversing journal.",
};

describe("readable change v2", () => {
  it("parses a journal preview and keeps every amount an exact string", () => {
    const parsed = readableChangeV2(journal);
    expect(parsed?.headline).toBe(journal.headline);
    expect(parsed?.amount).toBe("25.0000");
    expect(parsed?.accounts.kind).toBe("touched");
    if (parsed?.accounts.kind === "touched") {
      expect(parsed.accounts.lines[0]?.tax_role).toBe("TAX_RECEIVABLE");
      expect(parsed.accounts.total_debit).toBe("25.0000");
    }
    expect(parsed?.model_text[0]).toEqual({
      label: "Description",
      text: "copilot gate journal",
    });
  });

  it("parses a document preview with an explicit none for accounts and a tax effect", () => {
    const draft = {
      ...journal,
      headline: "Draft invoice for Customer Corp",
      accounts: {
        kind: "none",
        reason: "No ledger entry until a person issues it.",
      },
      tax: {
        kind: "effect",
        net: "100.0000",
        tax: "18.0000",
        total: "118.0000",
        by_code: [{ code: "GST18", rate: "18", tax: "18.0000" }],
      },
      lines: [
        {
          description: "Consulting",
          quantity: "2",
          unit_price: "50",
          discount_percent: null,
          tax_code: "GST18",
        },
      ],
    };
    const parsed = readableChangeV2(draft);
    expect(parsed?.accounts).toEqual(draft.accounts);
    expect(parsed?.tax.kind).toBe("effect");
    expect(parsed?.lines[0]?.unit_price).toBe("50");
  });

  it("refuses anything that is not a v2 change, never guessing", () => {
    expect(readableChangeV2(null)).toBeNull();
    expect(readableChangeV2({})).toBeNull();
    expect(
      readableChangeV2({ headline: "Draft invoice", effect: "x" }),
    ).toBeNull();
    expect(readableChangeV2({ ...journal, version: 1 })).toBeNull();
    expect(readableChangeV2({ ...journal, headline: "  " })).toBeNull();
    expect(readableChangeV2({ ...journal, amount: 25 })).toBeNull();
    expect(readableChangeV2({ ...journal, amount: "25.0x" })).toBeNull();
    expect(
      readableChangeV2({
        ...journal,
        accounts: { kind: "touched", lines: [] },
      }),
    ).toBeNull();
    expect(
      readableChangeV2({ ...journal, tax: { kind: "effect", net: "1.0000" } }),
    ).toBeNull();
  });
});

describe("rule words", () => {
  it("reads the rule the server derived", () => {
    expect(
      ruleWords({
        outcome_words: "Held",
        rule_words: "every action waits for a person (Review everything)",
        text: "Held: every action waits for a person (Review everything)",
      })?.text,
    ).toBe("Held: every action waits for a person (Review everything)");
    expect(ruleWords(null)).toBeNull();
    expect(ruleWords({ text: "x" })).toBeNull();
  });

  it("splits an approval read row into its readable change and its rule", () => {
    const row: JsonRecord = {
      approval_id: "6f9619ff-8b86-d011-b42d-00c04fc964ff",
      readable: journal,
      rule: {
        outcome_words: "Done on its own",
        rule_words: "Post journals up to 100.0000 USD in an open period",
        text: "Done on its own: Post journals up to 100.0000 USD in an open period",
      },
    };
    const words = approvalWords(row);
    expect(words.readable?.headline).toBe(journal.headline);
    expect(words.rule?.outcome_words).toBe("Done on its own");
    expect(approvalWords({ readable: null, rule: null })).toEqual({
      readable: null,
      rule: null,
    });
  });
});

describe("readable view", () => {
  const v1 = {
    headline: "Draft invoice for Acme Ltd",
    amount: "236.0000",
    currency: "INR",
    net: "200.0000",
    tax: "36.0000",
    memo: "March consulting",
    reason: "Wrong quantity",
    lines: [
      null,
      { description: 7 },
      { description: "Consulting", quantity: "2", unit_price: "100" },
    ],
    effect: "Creates a draft invoice only.",
    undo: "A person can discard the draft.",
    posts: false,
  };

  it("passes a v2 change through unchanged", () => {
    const view = readableView(journal);
    expect(view?.version).toBe(2);
    expect(view?.effect).toBeNull();
    expect(view?.accounts?.kind).toBe("touched");
    expect(view?.undo).toBe(journal.undo);
  });

  it("upgrades an older preview, leaving what it could not say as null", () => {
    const view = readableView(v1);
    expect(view?.version).toBe(1);
    expect(view?.headline).toBe("Draft invoice for Acme Ltd");
    expect(view?.accounts).toBeNull();
    expect(view?.tax).toEqual({
      kind: "effect",
      net: "200.0000",
      tax: "36.0000",
      total: "236.0000",
      by_code: [],
    });
    expect(view?.model_text).toEqual([
      { label: "Reason", text: "Wrong quantity" },
      { label: "Note", text: "March consulting" },
    ]);
    expect(view?.lines).toHaveLength(1);
    expect(view?.lines[0]?.unit_price).toBe("100");
    expect(view?.effect).toBe("Creates a draft invoice only.");
  });

  it("keeps a missing or non-string amount out of the view", () => {
    expect(readableView({ ...v1, amount: 5 })?.amount).toBeNull();
    expect(readableView({ ...v1, amount: 5 })?.tax).toBeNull();
    expect(readableView({ headline: "Dispute INV-0001" })?.amount).toBeNull();
  });

  it("returns null for no preview, an empty one, or a malformed v2", () => {
    expect(readableView(null)).toBeNull();
    expect(readableView(undefined)).toBeNull();
    expect(readableView({})).toBeNull();
    expect(readableView("text")).toBeNull();
    expect(readableView([v1])).toBeNull();
    expect(readableView({ amount: "1.0000" })).toBeNull();
    expect(readableView({ ...journal, undo: "" })).toBeNull();
  });
});
