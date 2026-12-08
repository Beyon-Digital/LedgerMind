//! The picture that says what a row or a choice is, so a list is read by sight
//! first. Decorative: the words beside it still carry the meaning.

import type {
  ComingUpKind,
  DoneForYouItem,
  NeedItem,
  NeedKind,
} from "@finops/api-client";
import type { IconName } from "@finops/icons";

const COMING_UP: Record<ComingUpKind, IconName> = {
  receivable_due: "money-in",
  payable_due: "money-out",
  approval_expiring: "shield",
  proposal_expiring: "sparkles",
  period_end: "close-period",
  expected_supplier_bill: "receipt",
  expected_bank_statement: "bank",
};

export function comingUpIcon(kind: ComingUpKind): IconName {
  return COMING_UP[kind] ?? "calendar";
}

const RECORDS: Record<string, IconName> = {
  invoice: "document",
  bill: "receipt",
  party: "users",
  item: "package",
  bank_line: "bank",
  gst_return: "tax",
};

const NEEDS: Record<NeedKind, IconName> = {
  approval: "shield",
  work_item: "tasks",
  chat_proposal: "ask",
  trigger_run: "automation",
  suggestion: "sparkles",
};

/** The record that waits, when it is known; else who is asking. */
export function needIcon(item: Pick<NeedItem, "kind" | "record">): IconName {
  return RECORDS[item.record?.kind ?? ""] ?? NEEDS[item.kind] ?? "tasks";
}

export function doneIcon(item: Pick<DoneForYouItem, "record">): IconName {
  if (item.record?.kind === "journal") return "accounting";
  if (item.record?.kind === "document") return "document";
  if (item.record?.kind === "open_item") return "receipt";
  return "sparkles";
}

/** Rows that differ by state: the picture follows the badge's tone. */
export function stateIcon(tone: string): IconName {
  if (tone === "success") return "success";
  if (tone === "danger") return "error";
  if (tone === "warning") return "clock";
  return "info";
}

const ACCOUNT_TYPES: Record<string, IconName> = {
  ASSET: "wallet",
  LIABILITY: "payments",
  EQUITY: "group",
  REVENUE: "money-in",
  EXPENSE: "money-out",
};

export function accountTypeIcon(type: string): IconName {
  return ACCOUNT_TYPES[type.toUpperCase()] ?? "accounting";
}

const DOCUMENT_TYPES: Record<string, IconName> = {
  SUPPLIER_BILL: "receipt",
  RECEIPT: "expenses",
  BANK_STATEMENT: "bank",
};

export function documentTypeIcon(type: string): IconName {
  return DOCUMENT_TYPES[type] ?? "document";
}

const EXPENSE_CATEGORIES: Record<string, IconName> = {
  TRAVEL: "arrow",
  MEALS: "receipt",
  SUPPLIES: "package",
  SOFTWARE: "tool",
  OTHER: "more",
};

export function expenseCategoryIcon(category: string): IconName {
  return EXPENSE_CATEGORIES[category] ?? "expenses";
}

/** Stock or money in points down into the books, out points away. */
export function movementIcon(delta: string | null | undefined): IconName {
  return delta?.startsWith("-") ? "arrow" : "down";
}
