import { describe, expect, it } from "vitest";

import type { BankRule } from "./api";
import {
  autoApplyRefusal,
  conditionWords,
  emptyRule,
  formOf,
  previewCandidate,
  ruleErrors,
  rulePayload,
  type RuleForm,
} from "./model";

const rule = (over: Partial<BankRule> = {}): BankRule => ({
  rule_id: "r1",
  name: "Bank charges",
  status: "ACTIVE",
  priority: 1,
  direction: "OUT",
  text_op: "CONTAINS",
  text_value: "charges",
  amount_min: null,
  amount_max: "99999999999999999999.5000",
  bank_account_id: null,
  bank_account_name: null,
  account_id: "a1",
  account_number: "6200",
  account_name: "Bank fees",
  paused: false,
  tax_code: null,
  party_id: null,
  party_name: null,
  memo: null,
  auto_apply: true,
  row_version: 3,
  applied_count: 0,
  ...over,
});
const form = (over: Partial<RuleForm> = {}): RuleForm => ({
  ...emptyRule(),
  name: " Rent ",
  text: " rent ",
  account: { id: "a1", label: "Rent" },
  ...over,
});

describe("bank rule payload", () => {
  it("sends every field, so an edit that changes nothing clears nothing", () => {
    const saved = rule({ bank_account_id: "b1", memo: "Fees" });
    expect(rulePayload(formOf(saved), saved)).toEqual({
      rule_id: "r1",
      expected_version: 3,
      name: "Bank charges",
      direction: "OUT",
      text_op: "CONTAINS",
      text_value: "charges",
      amount_min: null,
      amount_max: "99999999999999999999.5",
      bank_account_id: "b1",
      account_id: "a1",
      tax_code: null,
      party_id: null,
      catalog_item_id: null,
      hsn_sac: null,
      memo: "Fees",
      priority: null,
      auto_apply: true,
    });
  });

  it("turns each kind of amount into a lowest and a highest", () => {
    const amounts = (over: Partial<RuleForm>) => {
      const payload = rulePayload(form({ min: "10.50", max: "20", ...over }), null);
      return [payload.amount_min, payload.amount_max];
    };
    expect(amounts({ amount: "ANY" })).toEqual([null, null]);
    expect(amounts({ amount: "EXACT" })).toEqual(["10.50", "10.50"]);
    expect(amounts({ amount: "MIN" })).toEqual(["10.50", null]);
    expect(amounts({ amount: "MAX" })).toEqual([null, "20"]);
    expect(amounts({ amount: "RANGE" })).toEqual(["10.50", "20"]);
  });

  it("reads an amount back as the kind it was saved as", () => {
    expect(formOf(rule({ amount_min: "5.0000", amount_max: "5.0000" })).amount).toBe("EXACT");
    expect(formOf(rule({ amount_min: "5.0000", amount_max: "6.0000" })).amount).toBe("RANGE");
    expect(formOf(rule({ amount_min: null, amount_max: null })).amount).toBe("ANY");
  });
});

describe("what a rule can be", () => {
  it("cannot post on its own when it makes a bill or an invoice", () => {
    const contact = { id: "p1", label: "Landlord" };
    expect(autoApplyRefusal(form())).toBeNull();
    expect(autoApplyRefusal(form({ direction: "IN", contact }))).toBeNull();
    expect(autoApplyRefusal(form({ contact }))).toMatch(/money out to a contact/);
    expect(autoApplyRefusal(form({ contact, taxCode: "GST18" }))).toMatch(/tax code.*bill/);
    expect(autoApplyRefusal(form({ direction: "IN", contact, taxCode: "GST18" }))).toMatch(
      /tax code.*invoice/,
    );
    expect(rulePayload(form({ contact, autoApply: true }), null).auto_apply).toBe(false);
  });

  it("asks for what is missing, and compares amounts exactly", () => {
    expect(ruleErrors(emptyRule())).toMatchObject({
      name: "Name this rule.",
      text: "Enter the text to look for.",
      account: "Choose an account.",
    });
    const range = (min: string, max: string) => ruleErrors(form({ amount: "RANGE", min, max }));
    expect(range("99999999999999999999.0002", "99999999999999999999.0001").max).toMatch(/less/);
    expect(range("99999999999999999999.0001", "99999999999999999999.0002").max).toBeUndefined();
    expect(range("1,000", "2000").min).toMatch(/such as/);
    expect(range("0.0000", "1").min).toMatch(/above zero/);
  });

  it("previews before there is a name or an account, and asks nothing new for them", () => {
    const base = previewCandidate(form({ name: "" }));
    expect(base).not.toBeNull();
    expect(previewCandidate(form({ name: "X", memo: "Y", autoApply: true }))).toBe(base);
    expect(previewCandidate(form({ account: null }))).toBe(base);
    expect(previewCandidate(form({ text: "" }))).toBeNull();
    expect(previewCandidate(form({ amount: "MIN", min: "" }))).toBeNull();
  });

  it("says what was bought only where a bill is made, and an item or a code, never both", () => {
    const contact = { id: "p1", label: "Landlord" };
    const bought = { item: { id: "i-1", label: "Toner" }, code: "8443" };
    const said = (over: Partial<RuleForm>) => {
      const payload = rulePayload(form({ bought, ...over }), null);
      return [payload.catalog_item_id, payload.hsn_sac];
    };
    expect(said({ contact })).toEqual(["i-1", null]);
    expect(said({ contact, bought: { item: null, code: "8443" } })).toEqual([null, "8443"]);
    expect(said({})).toEqual([null, null]);
    expect(said({ contact, direction: "IN" })).toEqual([null, null]);
    // An edit sends every field, so what was saved is read back.
    const saved = rule({ catalog_item_id: "i-1", catalog_item_label: "Toner", hsn_sac: null });
    expect(formOf(saved).bought).toEqual({ item: { id: "i-1", label: "Toner" }, code: "" });
  });

  it("says which lines it is for", () => {
    expect(conditionWords(rule({ amount_max: "500.0000", bank_account_name: "Current" }))).toBe(
      "Money out contains “charges” · 500.00 or less · Current",
    );
  });
});
