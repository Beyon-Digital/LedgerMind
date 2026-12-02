import { describe, expect, it } from "vitest";
import {
  creditsCaption,
  ledgerLabel,
  modelOptionLabel,
  shortCredits,
  signedCredits,
} from "./creditWords";

describe("credit words", () => {
  it("writes a balance as a short number", () => {
    expect(shortCredits("123.450000")).toBe("123.5");
    expect(shortCredits("0.000000")).toBe("0");
    expect(shortCredits("1250000.000000")).toBe("1.3M");
  });

  it("signs a ledger amount: a credit gets a plus, a debit keeps its minus", () => {
    expect(signedCredits("10.000000")).toBe("+10");
    expect(signedCredits("-1.250000")).toBe("-1.25");
    expect(signedCredits("0.000000")).toBe("0");
  });

  it("captions an answer with what it used, and says nothing for none", () => {
    expect(creditsCaption("1.250000")).toBe("1.25 credits");
    expect(creditsCaption("1.000000")).toBe("1 credit");
    expect(creditsCaption("-0.500000")).toBe("0.5 credits");
    expect(creditsCaption("0.000000")).toBeNull();
    expect(creditsCaption(null)).toBeNull();
    expect(creditsCaption(undefined)).toBeNull();
    expect(creditsCaption("")).toBeNull();
  });

  it("names a ledger row by its note, its purpose, then its kind", () => {
    expect(ledgerLabel({ kind: "GRANT", memo: " Top-up ", purpose: "copilot.run" })).toBe("Top-up");
    expect(ledgerLabel({ kind: "DEBIT", memo: null, purpose: "copilot.run" })).toBe("Copilot run");
    expect(ledgerLabel({ kind: "SIGNUP", memo: null, purpose: null })).toBe("Welcome credits");
  });

  it("adds a model's price to its name only when it is not the standard one", () => {
    expect(modelOptionLabel({ model_id: "claude-x", credit_multiplier: "2.000000" })).toBe(
      "claude-x · 2×",
    );
    expect(modelOptionLabel({ model_id: "claude-x", credit_multiplier: "0.5" })).toBe(
      "claude-x · 0.5×",
    );
    expect(modelOptionLabel({ model_id: "claude-x", credit_multiplier: "1.000000" })).toBe(
      "claude-x",
    );
    expect(modelOptionLabel({ model_id: "claude-x" })).toBe("claude-x");
    expect(modelOptionLabel({ model_id: "claude-x", credit_multiplier: null })).toBe("claude-x");
  });
});
