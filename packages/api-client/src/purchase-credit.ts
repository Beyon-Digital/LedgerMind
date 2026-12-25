//! Input credit on money already paid (spec `.kiro/specs/expense-credit/`): what
//! a paid expense or a bank line bought, what would be claimed before it is
//! saved, what an issued bill claimed, and the tax a vendor advance would
//! withhold. Money is a decimal string with four digits, never a number.
//!
//! `purchases.expense.record`, `banking.line.categorize` and each line of
//! `expenses.claim.register` take the fields of {@link PurchaseFacts} beside
//! their own. A claim's line also takes `supplier_invoice`
//! ({@link SupplierInvoice}). A bank rule takes `catalog_item_id` or
//! `hsn_sac`, never `itc_override`: whoever files a line decides that line.

import { unwrapV2Read } from "./finance-v2";
import type {
  JsonValue,
  MoneyString,
  UuidString,
} from "./finance-v2.generated";
import { requestJson } from "./http";
import type { CallOptions } from "./http";
import type {
  ItcOutcome,
  LineInputCredit,
  WithholdingRateSource,
} from "./india-tax";

/** What was bought: an item or a code, not both. Allowed only where a bill is
 * made: money out with a vendor or a tax code. */
export interface PurchaseFacts {
  catalog_item_id?: UuidString | null;
  /** HSN or SAC: 4, 6 or 8 digits. */
  hsn_sac?: string | null;
  /** A person's own answer, with a reason of at least 10 characters. Needs a tax
   * code. */
  itc_override?: {
    outcome: Exclude<ItcOutcome, "UNREVIEWED">;
    reason: string;
  } | null;
}

/** The supplier's own invoice behind a line of an expense claim, all of it or
 * none. Without it the line's tax goes to cost, because nothing else finds it in
 * GSTR-2B. */
export interface SupplierInvoice {
  gstin: string;
  number: string;
  /** `YYYY-MM-DD`, not after the claim's report date. */
  date: string;
}

/** Why the tax is claimed or goes to cost. */
export type CreditWhy =
  /** There is no tax. */
  | "NO_TAX"
  /** The tax registration has no credit rules, so the tax is claimed. */
  | "NOT_CHECKED"
  /** Claimed: the rules were checked and none blocks it. */
  | "NO_RULE_BLOCKS"
  /** To cost: a rule blocks it, `input_credit.reason` says which. */
  | "RULE"
  /** To cost: a claim's line without its {@link SupplierInvoice}. */
  | "NO_SUPPLIER_INVOICE"
  /** Nobody has said what was bought, or the code is too short to tell. */
  | "UNDECIDED"
  | "COMPOSITION"
  | "STATED_BY_PERSON";

export interface PurchasePreview {
  /** What saving makes. A journal carries no tax. */
  makes: "BILL" | "INVOICE" | "JOURNAL";
  currency: string;
  amount: MoneyString;
  net: MoneyString;
  tax_code: string | null;
  /** What the supplier charged. */
  tax: MoneyString;
  /** What the business owes on it itself, under reverse charge. */
  self_assessed: MoneyString;
  components: { name: string; rate: string; tax_amount: MoneyString }[];
  /** The next five are absent for an invoice (money in). */
  claimed?: MoneyString;
  to_cost?: MoneyString;
  /** The net and the tax that goes to cost: what the account is charged. */
  cost?: MoneyString;
  why?: CreditWhy;
  input_credit?: LineInputCredit | null;
}

export interface LinePreview extends PurchasePreview {
  bank_line_id: UuidString;
  accounting_date: string;
}

/** On `banking/preview_rules`: what the rule under test would lead to; `null`
 * when it makes no bill. */
export type RuleCredit =
  | {
      makes: "BILL";
      why: CreditWhy;
      input_credit: LineInputCredit | null;
    }
  /** Filing a line by it would be refused, for this reason. */
  | { problem: string };

export interface IssuedCreditLine {
  line_id: UuidString;
  ordinal: number;
  description: string;
  catalog_item_id: UuidString | null;
  account_id: UuidString | null;
  net: MoneyString;
  tax_code: string | null;
  hsn_sac: string | null;
  charge_basis: "SUPPLIER" | "REVERSE_CHARGE" | null;
  tax: MoneyString;
  claimed: MoneyString;
  to_cost: MoneyString;
  why: CreditWhy;
  input_credit: LineInputCredit | null;
}

/** Frozen when the bill or debit note was issued. */
export interface IssuedCredit {
  header_id: UuidString;
  /** Of `tax`, `claimed` and `to_cost`: the books' own. */
  currency: string;
  /** Of `net`. */
  document_currency: string;
  input_credit_checked: boolean;
  claimed: MoneyString;
  to_cost: MoneyString;
  lines: IssuedCreditLine[];
}

export interface VendorAdvancePreview {
  section: string;
  currency: string;
  accounting_date: string;
  /** What the vendor gets. */
  cash: MoneyString;
  rate: string;
  rate_source: WithholdingRateSource;
  certificate_number: string | null;
  deductee_kind: string | null;
  has_pan: boolean;
  /** What is withheld. */
  amount: MoneyString;
  /** Both together: what the vendor's advance account is charged. */
  advance: MoneyString;
  /** Nothing is withheld yet; the bill this pays for will count in full. */
  below_threshold: boolean;
  /** The rates are bundled and not yet reviewed. */
  approximate: boolean;
}

const WHY_WORDS: Record<CreditWhy, string> = {
  NO_TAX: "No tax on this.",
  NOT_CHECKED: "Claimed. The tax registration has no credit rules to check.",
  NO_RULE_BLOCKS: "Claimed as input credit.",
  RULE: "Added to the cost: this kind of purchase cannot be claimed.",
  NO_SUPPLIER_INVOICE:
    "Added to the cost. To claim it, enter the supplier's GSTIN, invoice number and date.",
  UNDECIDED:
    "Added to the cost until you say what was bought. Choose an item or enter its HSN or SAC code.",
  COMPOSITION: "Added to the cost: the composition scheme claims nothing.",
  STATED_BY_PERSON: "As you decided, with your reason.",
};

/** One plain sentence for a preview or an issued line. */
export function creditWhyWords(
  why: CreditWhy,
  credit?: LineInputCredit | null,
): string {
  // A person may claim, or decline to: the outcome says which.
  if (why === "STATED_BY_PERSON" && credit)
    return credit.eligibility === "ELIGIBLE"
      ? "Claimed, for the reason given."
      : "Added to the cost, for the reason given.";
  // The workspace's default may claim what nobody has decided.
  if (why === "UNDECIDED" && credit?.eligibility === "ELIGIBLE")
    return "Claimed, though nobody has said what was bought.";
  return WHY_WORDS[why];
}

async function ask<T>(
  path: string,
  body: Record<string, unknown>,
  options: CallOptions,
): Promise<T> {
  return unwrapV2Read<T>(
    await requestJson<JsonValue>(
      `/api/v2/finance/reads/${path}`,
      { method: "POST", body: JSON.stringify(body) },
      options,
    ),
  );
}

async function read<T>(
  path: string,
  params: Record<string, string>,
  options: CallOptions,
): Promise<T> {
  return unwrapV2Read<T>(
    await requestJson<JsonValue>(
      `/api/v2/finance/reads/${path}?${new URLSearchParams(params).toString()}`,
      {},
      options,
    ),
  );
}

export const purchaseCredit = {
  /** What `purchases.expense.record` would make of these fields. Refused as the
   * command would be, for the same reasons. */
  previewExpense: (
    input: PurchaseFacts & {
      expense_date: string;
      currency: string;
      /** What left the bank, tax included. */
      amount: MoneyString;
      vendor_party_id?: UuidString | null;
      tax_code?: string | null;
    },
    options: CallOptions = {},
  ): Promise<PurchasePreview> =>
    ask<PurchasePreview>("purchases/preview_expense", { ...input }, options),

  /** What `banking.line.categorize` would make of this line. */
  previewLine: (
    input: PurchaseFacts & {
      bank_line_id: UuidString;
      party_id?: UuidString | null;
      tax_code?: string | null;
      accounting_date?: string | null;
    },
    options: CallOptions = {},
  ): Promise<LinePreview> =>
    ask<LinePreview>("banking/preview_line", { ...input }, options),

  /** What a line of `expenses.claim.register` would claim. */
  previewClaimLine: (
    input: PurchaseFacts & {
      /** Who is owed the money: the employee, or the card provider. */
      party_id: UuidString;
      /** The claim's report date. */
      report_date: string;
      currency: string;
      /** The amount on the receipt, tax included. */
      amount: MoneyString;
      tax_code?: string | null;
      supplier_invoice?: SupplierInvoice | null;
    },
    options: CallOptions = {},
  ): Promise<PurchasePreview> =>
    ask<PurchasePreview>("expenses/preview_claim_line", { ...input }, options),

  /** What became of the tax on an issued bill or debit note, line by line. */
  issued: (
    headerId: UuidString,
    options: CallOptions = {},
  ): Promise<IssuedCredit> =>
    read<IssuedCredit>(
      "commercial/issued_input_credit",
      { header_id: headerId },
      options,
    ),

  /** The income tax a payment on account to a vendor would withhold. */
  previewVendorAdvance: (
    input: {
      party_id: UuidString;
      section: string;
      currency: string;
      amount: MoneyString;
      accounting_date: string;
    },
    options: CallOptions = {},
  ): Promise<VendorAdvancePreview> =>
    read<VendorAdvancePreview>(
      "payments/preview_vendor_advance",
      { ...input },
      options,
    ),
};
