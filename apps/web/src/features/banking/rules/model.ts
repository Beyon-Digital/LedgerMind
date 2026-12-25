//! What a person fills in for a bank rule, and the command it becomes. Amounts
//! stay the text that was typed.

import { formatAmount, scaledMoney, type JsonRecord } from "@finops/api-client";
import type { PickerItem } from "@finops/ui/primitives";

import { trimPrice } from "../../items/itemModel";
import type { Bought } from "../../india/PurchaseCredit";
import type { BankRule, Direction, TextOp } from "./api";

export type AmountKind = "ANY" | "EXACT" | "MIN" | "MAX" | "RANGE";

export interface RuleForm {
  name: string;
  direction: Direction;
  textOp: TextOp;
  text: string;
  amount: AmountKind;
  /** The one amount of "exactly" and "at least", and the lower of a range. */
  min: string;
  /** The one amount of "at most", and the upper of a range. */
  max: string;
  bankAccountId: string | null;
  account: PickerItem | null;
  contact: PickerItem | null;
  taxCode: string | null;
  /** What was bought, for a rule that makes a bill: an item or a code. */
  bought: Bought;
  memo: string;
  autoApply: boolean;
}

export const TEXT_OPS: ReadonlyArray<{ value: TextOp; label: string }> = [
  { value: "CONTAINS", label: "Contains" },
  { value: "STARTS_WITH", label: "Starts with" },
  { value: "EQUALS", label: "Is exactly" },
];

export const AMOUNT_KINDS: ReadonlyArray<{ value: AmountKind; label: string }> = [
  { value: "ANY", label: "Any amount" },
  { value: "EXACT", label: "Exactly" },
  { value: "MIN", label: "At least" },
  { value: "MAX", label: "At most" },
  { value: "RANGE", label: "Between" },
];

export const emptyRule = (): RuleForm => ({
  name: "",
  direction: "OUT",
  textOp: "CONTAINS",
  text: "",
  amount: "ANY",
  min: "",
  max: "",
  bankAccountId: null,
  account: null,
  contact: null,
  taxCode: null,
  bought: { item: null, code: "" },
  memo: "",
  autoApply: false,
});

function amountKind(min: string | null, max: string | null): AmountKind {
  if (min !== null && max !== null) return min === max ? "EXACT" : "RANGE";
  return min !== null ? "MIN" : max !== null ? "MAX" : "ANY";
}

export function formOf(rule: BankRule): RuleForm {
  return {
    name: rule.name,
    direction: rule.direction,
    textOp: rule.text_op,
    text: rule.text_value,
    amount: amountKind(rule.amount_min, rule.amount_max),
    min: trimPrice(rule.amount_min ?? ""),
    max: trimPrice(rule.amount_max ?? ""),
    bankAccountId: rule.bank_account_id,
    account: {
      id: rule.account_id,
      label: rule.account_name ?? "Account",
      detail: rule.account_number ?? undefined,
    },
    contact: rule.party_id ? { id: rule.party_id, label: rule.party_name ?? "Contact" } : null,
    taxCode: rule.tax_code,
    bought: {
      item: rule.catalog_item_id
        ? { id: rule.catalog_item_id, label: rule.catalog_item_label ?? "Item" }
        : null,
      code: rule.hsn_sac ?? "",
    },
    memo: rule.memo ?? "",
    autoApply: rule.auto_apply,
  };
}

/** Why a rule cannot post on its own, or null when it can. The server makes a
 * bill or an invoice for these, which always takes a person. */
export function autoApplyRefusal(
  form: Pick<RuleForm, "direction" | "contact" | "taxCode">,
): string | null {
  if (form.taxCode) {
    return form.direction === "IN"
      ? "Not available with a tax code. Each line makes an invoice, so someone accepts it."
      : "Not available with a tax code. Each line makes a bill, so someone accepts it.";
  }
  return form.direction === "OUT" && form.contact
    ? "Not available for money out to a contact. Each line makes a bill, so someone accepts it."
    : null;
}

const needsMin = (kind: AmountKind) => kind === "EXACT" || kind === "MIN" || kind === "RANGE";
const needsMax = (kind: AmountKind) => kind === "MAX" || kind === "RANGE";

export type RuleErrors = Partial<
  Record<
    | "name"
    | "text"
    | "min"
    | "max"
    | "bankAccount"
    | "account"
    | "contact"
    | "tax"
    | "bought"
    | "autoApply",
    string
  >
>;

const amountProblem = (text: string): string | undefined =>
  !/^\d+(\.\d{1,4})?$/.test(text.trim())
    ? "Enter an amount such as 1000.00."
    : scaledMoney(text) === 0n
      ? "Enter an amount above zero."
      : undefined;

export function ruleErrors(form: RuleForm): RuleErrors {
  const errors: RuleErrors = {};
  if (!form.name.trim()) errors.name = "Name this rule.";
  if (!form.text.trim()) errors.text = "Enter the text to look for.";
  if (!form.account) errors.account = "Choose an account.";
  if (needsMin(form.amount)) errors.min = amountProblem(form.min);
  if (needsMax(form.amount)) errors.max = amountProblem(form.max);
  if (
    form.amount === "RANGE" &&
    !errors.min &&
    !errors.max &&
    scaledMoney(form.min) > scaledMoney(form.max)
  ) {
    errors.max = "This is less than the first amount.";
  }
  return errors;
}

export const hasErrors = (errors: RuleErrors): boolean => Object.values(errors).some(Boolean);

/** What was bought says anything only where a bill is made. */
const boughtPayload = (form: RuleForm): JsonRecord => {
  const bill = form.direction === "OUT" && form.contact !== null;
  return {
    catalog_item_id: bill ? (form.bought.item?.id ?? null) : null,
    hsn_sac: bill && !form.bought.item ? form.bought.code || null : null,
  };
};

/** The body of `banking.rule.upsert`. An edit sends every field, so what is
 * left out here would be cleared. */
export function rulePayload(form: RuleForm, saved: BankRule | null): JsonRecord {
  const min = needsMin(form.amount) ? form.min.trim() : null;
  return {
    rule_id: saved?.rule_id ?? null,
    expected_version: saved?.row_version ?? null,
    name: form.name.trim(),
    direction: form.direction,
    text_op: form.textOp,
    text_value: form.text.trim(),
    amount_min: min,
    amount_max: form.amount === "EXACT" ? min : needsMax(form.amount) ? form.max.trim() : null,
    bank_account_id: form.bankAccountId,
    account_id: form.account?.id ?? null,
    tax_code: form.taxCode,
    party_id: form.contact?.id ?? null,
    ...boughtPayload(form),
    memo: form.memo.trim() || null,
    priority: null,
    auto_apply: form.autoApply && autoApplyRefusal(form) === null,
  };
}

/** The unsaved rule to preview, or null while it says too little to match. It
 * holds only what decides which lines match and what becomes of their tax, so
 * the rest asks nothing new. */
export function previewCandidate(form: RuleForm): string | null {
  const { text, min, max } = ruleErrors(form);
  if (text || min || max) return null;
  const {
    direction,
    text_op,
    text_value,
    amount_min,
    amount_max,
    bank_account_id,
    tax_code,
    party_id,
    catalog_item_id,
    hsn_sac,
  } = rulePayload(form, null);
  return JSON.stringify({
    direction,
    text_op,
    text_value,
    amount_min,
    amount_max,
    bank_account_id,
    tax_code,
    party_id,
    catalog_item_id,
    hsn_sac,
  });
}

const TEXT_WORDS: Record<TextOp, string> = {
  CONTAINS: "contains",
  STARTS_WITH: "starts with",
  EQUALS: "is",
};

/** Which lines a rule is for, in one line. */
export function conditionWords(rule: BankRule): string {
  const money = (amount: string | null) => formatAmount(amount, null);
  const amount = {
    ANY: null,
    EXACT: money(rule.amount_min),
    MIN: `${money(rule.amount_min)} or more`,
    MAX: `${money(rule.amount_max)} or less`,
    RANGE: `${money(rule.amount_min)} to ${money(rule.amount_max)}`,
  }[amountKind(rule.amount_min, rule.amount_max)];
  return [
    `${rule.direction === "IN" ? "Money in" : "Money out"} ${TEXT_WORDS[rule.text_op]} “${rule.text_value}”`,
    amount,
    rule.bank_account_name,
  ]
    .filter(Boolean)
    .join(" · ");
}

/** Where a rule sends a line, in one line. */
export const outcomeWords = (rule: BankRule): string =>
  [
    rule.account_name,
    rule.party_name,
    rule.tax_code,
    rule.catalog_item_label ?? (rule.hsn_sac ? `HSN or SAC ${rule.hsn_sac}` : null),
  ]
    .filter(Boolean)
    .join(" · ");
