/**
 * The readable change (v2) of an AI write, and the rule in words, as the
 * server's `get_approval` and `list_approvals` reads serve them. One parser
 * feeds the web and the mobile app. Money stays an exact string end to end:
 * nothing here converts an amount to a number.
 */
import type { JsonRecord, MoneyString } from "./finance-v2";

export interface ReadableChangeEntry {
  subject: string;
  field: string;
  before: string | null;
  after: string | null;
}

export type TaxRole = "TAX_PAYABLE" | "TAX_RECEIVABLE";

export interface ReadableAccountLine {
  number: string;
  name: string;
  debit: MoneyString;
  credit: MoneyString;
  tax_role: TaxRole | null;
}

export type ReadableAccounts =
  | {
      kind: "touched";
      lines: ReadableAccountLine[];
      total_debit: MoneyString;
      total_credit: MoneyString;
      /** "and N more lines" when the list was shortened; totals stay exact. */
      more: string | null;
    }
  | { kind: "none"; reason: string };

export interface ReadableTaxByCode {
  code: string;
  rate: string | null;
  tax: MoneyString;
}

export type ReadableTax =
  | {
      kind: "effect";
      net: MoneyString;
      tax: MoneyString;
      total: MoneyString;
      by_code: ReadableTaxByCode[];
    }
  | { kind: "none"; reason: string };

export interface ReadableLineV2 {
  description: string;
  quantity: string;
  unit_price: string;
  discount_percent: string | null;
  tax_code: string | null;
}

/** Text a model wrote: show it quoted and labelled as written by Copilot. */
export interface ReadableModelText {
  label: string;
  text: string;
}

export interface ReadableChangeV2 {
  version: 2;
  /** The subject by name, never a bare id. */
  headline: string;
  amount: MoneyString | null;
  currency: string | null;
  changes: ReadableChangeEntry[];
  accounts: ReadableAccounts;
  tax: ReadableTax;
  lines: ReadableLineV2[];
  model_text: ReadableModelText[];
  undo: string;
}

/** The rule that allowed, held or refused a write. For people only. */
export interface RuleWords {
  /** "Done on its own", "Held", "Refused" or "Allowed". */
  outcome_words: string;
  rule_words: string;
  /** The one sentence to show: "Held: every action waits for a person". */
  text: string;
}

/** What an AI approval row adds to the approval read. */
export interface ApprovalWords {
  readable: ReadableChangeV2 | null;
  rule: RuleWords | null;
}

type Obj = Record<string, unknown>;

function isObj(v: unknown): v is Obj {
  return !!v && typeof v === "object" && !Array.isArray(v);
}

function text(v: unknown): string | null {
  return typeof v === "string" ? v : null;
}

function nonEmpty(v: unknown): string | null {
  const t = text(v);
  return t !== null && t.trim() !== "" ? t : null;
}

function money(v: unknown): MoneyString | null {
  const t = text(v);
  return t !== null && /^-?\d+(\.\d+)?$/.test(t) ? t : null;
}

function list<T>(v: unknown, one: (item: unknown) => T | null): T[] | null {
  if (!Array.isArray(v)) return null;
  const out: T[] = [];
  for (const item of v) {
    const parsed = one(item);
    if (parsed === null) return null;
    out.push(parsed);
  }
  return out;
}

function entry(v: unknown): ReadableChangeEntry | null {
  if (!isObj(v)) return null;
  const subject = nonEmpty(v.subject);
  const field = nonEmpty(v.field);
  if (subject === null || field === null) return null;
  return { subject, field, before: text(v.before), after: text(v.after) };
}

function accountLine(v: unknown): ReadableAccountLine | null {
  if (!isObj(v)) return null;
  const number = nonEmpty(v.number);
  const name = text(v.name);
  const debit = money(v.debit);
  const credit = money(v.credit);
  const role = v.tax_role;
  if (number === null || name === null || debit === null || credit === null) {
    return null;
  }
  if (role !== null && role !== "TAX_PAYABLE" && role !== "TAX_RECEIVABLE") {
    return null;
  }
  return { number, name, debit, credit, tax_role: role };
}

function accounts(v: unknown): ReadableAccounts | null {
  if (!isObj(v)) return null;
  if (v.kind === "none") {
    const reason = nonEmpty(v.reason);
    return reason === null ? null : { kind: "none", reason };
  }
  if (v.kind !== "touched") return null;
  const lines = list(v.lines, accountLine);
  const total_debit = money(v.total_debit);
  const total_credit = money(v.total_credit);
  if (lines === null || total_debit === null || total_credit === null) {
    return null;
  }
  return {
    kind: "touched",
    lines,
    total_debit,
    total_credit,
    more: text(v.more),
  };
}

function taxByCode(v: unknown): ReadableTaxByCode | null {
  if (!isObj(v)) return null;
  const code = nonEmpty(v.code);
  const tax = money(v.tax);
  return code === null || tax === null
    ? null
    : { code, rate: text(v.rate), tax };
}

function tax(v: unknown): ReadableTax | null {
  if (!isObj(v)) return null;
  if (v.kind === "none") {
    const reason = nonEmpty(v.reason);
    return reason === null ? null : { kind: "none", reason };
  }
  if (v.kind !== "effect") return null;
  const net = money(v.net);
  const taxTotal = money(v.tax);
  const total = money(v.total);
  const by_code = list(v.by_code, taxByCode);
  if (net === null || taxTotal === null || total === null || by_code === null) {
    return null;
  }
  return { kind: "effect", net, tax: taxTotal, total, by_code };
}

function line(v: unknown): ReadableLineV2 | null {
  if (!isObj(v)) return null;
  const description = text(v.description);
  const quantity = text(v.quantity);
  const unit_price = text(v.unit_price);
  if (description === null || quantity === null || unit_price === null) {
    return null;
  }
  return {
    description,
    quantity,
    unit_price,
    discount_percent: text(v.discount_percent),
    tax_code: text(v.tax_code),
  };
}

function modelText(v: unknown): ReadableModelText | null {
  if (!isObj(v)) return null;
  const label = nonEmpty(v.label);
  const body = nonEmpty(v.text);
  return label === null || body === null ? null : { label, text: body };
}

/** Parse an untrusted preview as a v2 readable change; `null` when it is not
 * one (an older preview, an empty one, or anything else). */
export function readableChangeV2(raw: unknown): ReadableChangeV2 | null {
  if (!isObj(raw) || raw.version !== 2) return null;
  const headline = nonEmpty(raw.headline);
  const undo = nonEmpty(raw.undo);
  const parsedAccounts = accounts(raw.accounts);
  const parsedTax = tax(raw.tax);
  const changes = list(raw.changes, entry);
  const lines = list(raw.lines, line);
  const model_text = list(raw.model_text, modelText);
  const amount = raw.amount === null ? null : money(raw.amount);
  if (
    headline === null ||
    undo === null ||
    parsedAccounts === null ||
    parsedTax === null ||
    changes === null ||
    lines === null ||
    model_text === null ||
    (raw.amount !== null && amount === null)
  ) {
    return null;
  }
  return {
    version: 2,
    headline,
    amount,
    currency: text(raw.currency),
    changes,
    accounts: parsedAccounts,
    tax: parsedTax,
    lines,
    model_text,
    undo,
  };
}

/** What a client renders. A v2 change as the server built it, or an older v1
 * preview (stored on approvals made before v2) upgraded to the same shape. The
 * fields the older shape could not carry are `null`, never invented. */
export interface ReadableView {
  /** The shape the preview arrived in. */
  version: 1 | 2;
  headline: string;
  amount: MoneyString | null;
  currency: string | null;
  changes: ReadableChangeEntry[];
  /** `null` when an older preview did not say. */
  accounts: ReadableAccounts | null;
  /** `null` when an older preview did not say. */
  tax: ReadableTax | null;
  lines: ReadableLineV2[];
  model_text: ReadableModelText[];
  /** A sentence about the effect; only older previews carry one. */
  effect: string | null;
  undo: string | null;
}

function v1Line(v: unknown): ReadableLineV2 | null {
  if (!isObj(v)) return null;
  const description = nonEmpty(v.description);
  if (description === null) return null;
  return {
    description,
    quantity: text(v.quantity) ?? "",
    unit_price: text(v.unit_price) ?? "",
    discount_percent: nonEmpty(v.discount_percent),
    tax_code: nonEmpty(v.tax_code),
  };
}

/** The older preview: a headline plus whatever amounts, text and lines it
 * carried. Anything that is not a string is dropped. */
function readableChangeV1(raw: Obj): ReadableView | null {
  const headline = nonEmpty(raw.headline);
  if (headline === null) return null;
  const amount = money(raw.amount);
  const net = money(raw.net);
  const taxAmount = money(raw.tax);
  const model_text: ReadableModelText[] = [];
  const reason = nonEmpty(raw.reason);
  const memo = nonEmpty(raw.memo);
  if (reason !== null) model_text.push({ label: "Reason", text: reason });
  if (memo !== null) model_text.push({ label: "Note", text: memo });
  return {
    version: 1,
    headline,
    amount,
    currency: nonEmpty(raw.currency),
    changes: [],
    accounts: null,
    tax:
      amount !== null && net !== null && taxAmount !== null
        ? {
            kind: "effect",
            net,
            tax: taxAmount,
            total: amount,
            by_code: [],
          }
        : null,
    lines: Array.isArray(raw.lines)
      ? raw.lines.flatMap((l) => v1Line(l) ?? [])
      : [],
    model_text,
    effect: nonEmpty(raw.effect),
    undo: nonEmpty(raw.undo),
  };
}

/** Parse an untrusted preview for display: a v2 change, else an older v1
 * preview, else `null` (then say it cannot be shown in words). */
export function readableView(raw: unknown): ReadableView | null {
  const v2 = readableChangeV2(raw);
  if (v2 !== null) return { ...v2, version: 2, effect: null };
  if (!isObj(raw) || raw.version === 2) return null;
  return readableChangeV1(raw);
}

/** Parse the rule words an approval read carries; `null` when absent. */
export function ruleWords(raw: unknown): RuleWords | null {
  if (!isObj(raw)) return null;
  const outcome_words = nonEmpty(raw.outcome_words);
  const rule_words = nonEmpty(raw.rule_words);
  const sentence = nonEmpty(raw.text);
  return outcome_words === null || rule_words === null || sentence === null
    ? null
    : { outcome_words, rule_words, text: sentence };
}

/** The readable change and the rule of one approval read row. */
export function approvalWords(row: JsonRecord): ApprovalWords {
  return {
    readable: readableChangeV2(row.readable),
    rule: ruleWords(row.rule),
  };
}
