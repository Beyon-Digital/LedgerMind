//! The picture that says what a row on Home or Tasks is about. Decorative: the
//! row's own words carry the meaning.

import type { ComingUpKind, NeedItem } from "@finops/api-client";
import type { IconName } from "@finops/icons";

const COMING_ICONS: Record<ComingUpKind, IconName> = {
  receivable_due: "money-in",
  payable_due: "money-out",
  approval_expiring: "shield",
  proposal_expiring: "ask",
  period_end: "close-period",
  expected_supplier_bill: "receipt",
  expected_bank_statement: "bank",
};

export function comingIcon(kind: ComingUpKind): IconName {
  return COMING_ICONS[kind] ?? "calendar";
}

/** Where the record behind a "Needs you" row lives says what it is. */
const RECORD_ICONS: Record<string, IconName> = {
  bill: "money-out",
  invoice: "money-in",
  party: "customers",
  payment_approval: "payments",
  expense_claims: "expenses",
  purchase_order: "procurement",
  procurement: "procurement",
  period_close: "close-period",
  journal: "book",
  bank: "bank",
  bank_account: "bank",
  evidence: "documents",
  tax_return: "tax",
};

const NEED_ICONS: Record<NeedItem["kind"], IconName> = {
  approval: "shield",
  work_item: "tasks",
  chat_proposal: "ask",
  trigger_run: "automation",
  suggestion: "sparkles",
};

export function needIcon(item: Pick<NeedItem, "kind" | "open">): IconName {
  return RECORD_ICONS[item.open?.href_kind ?? ""] ?? NEED_ICONS[item.kind] ?? "tasks";
}

/** By the first part of the operation Copilot ran, e.g. `journal.post`. */
const OPERATION_ICONS: Record<string, IconName> = {
  journal: "book",
  ledger: "book",
  commercial: "document",
  payables: "money-out",
  receivables: "money-in",
  payments: "payments",
  expenses: "expenses",
  recon: "bank",
  banking: "bank",
  tax: "tax",
  inventory: "inventory",
  procurement: "procurement",
};

export function operationIcon(operation: string): IconName {
  return OPERATION_ICONS[operation.split(".")[0] ?? ""] ?? "sparkles";
}
