//! The ways to start something that can be suggested. Each only opens a screen
//! (or Copilot's add menu): none saves, approves, pays or sends anything.

import {
  AlarmClock,
  BadgePercent,
  CalendarCheck,
  ChartColumn,
  CheckCheck,
  ClipboardCheck,
  FilePlus,
  FileText,
  FileUp,
  Landmark,
  ReceiptText,
  Send,
  Sparkles,
  Store,
  UserPlus,
  Wallet,
  type LucideIcon,
} from "@finops/ui/icons";
import type { AreaName } from "@finops/design-tokens";
import type { IconName } from "@finops/icons";

import type { Facts, Visit } from "./store";

/** The part of the product a screen belongs to. */
export type Area = "money" | "in" | "out" | "bank" | "documents" | "books" | "stock" | "tax" | "ai";

/** How much the loaded data says this matters now, and the count behind it. */
export interface Signal {
  score: number;
  count?: number;
}

export interface Action {
  id: string;
  label: string;
  icon: LucideIcon;
  /** The screen it opens. Without one, it hands a document to Copilot. */
  href?: string;
  areas: Area[];
  /** The server operation the screen leads to; hidden when the person may not. */
  operation?: string;
  signal?: (facts: Facts) => Signal;
}

/** What the hand-off to Copilot is remembered as. */
export const HAND_DOCUMENT = "hand:document";

const none: Signal = { score: 0 };
const waiting = (count: number | undefined, score: number): Signal =>
  count ? { score, count } : none;
const missing = (count: number | undefined, score: number): Signal =>
  count === 0 ? { score } : none;

export const ACTIONS: Action[] = [
  {
    id: "hand-document",
    label: "Hand Copilot a document",
    icon: Sparkles,
    areas: ["documents", "out", "ai"],
    operation: "evidence.register",
    signal: (f) => (f.expectedBills ? { score: 3.5 } : f.postings === 0 ? { score: 3 } : none),
  },
  {
    id: "review-needs",
    label: "Review what needs you",
    icon: CheckCheck,
    href: "/app/tasks",
    areas: [],
    signal: (f) => waiting(f.needsYou, 5),
  },
  {
    id: "overdue",
    label: "See overdue invoices",
    icon: AlarmClock,
    href: "/app/money/incoming",
    areas: ["money", "in"],
    signal: (f) => waiting(f.overdueReceivables, 4.5),
  },
  {
    id: "review-bills",
    label: "Review bills",
    icon: ClipboardCheck,
    href: "/app/money/bills",
    areas: ["money", "out"],
    signal: (f) => waiting(f.billsToReview, 4),
  },
  {
    id: "record-receipt",
    label: "Receive payment",
    icon: ReceiptText,
    href: "/app/money/receipts/new",
    areas: ["money", "in", "bank"],
    signal: (f) => (f.overdueReceivables ? { score: 2.5 } : f.receivables ? { score: 2 } : none),
  },
  {
    id: "prepare-payment",
    label: "Prepare a payment",
    icon: Send,
    href: "/app/money/payments/prepare",
    areas: ["money", "out"],
    signal: (f) =>
      f.billsDue ? { score: 3.5, count: f.billsDue } : f.payables ? { score: 1.5 } : none,
  },
  {
    id: "import-statement",
    label: "Import a bank statement",
    icon: Landmark,
    href: "/app/money/bank",
    areas: ["money", "bank", "books"],
    operation: "banking.import.stage",
    signal: (f) => waiting(f.expectedStatements, 4),
  },
  {
    id: "open-bank-account",
    label: "Open a bank account",
    icon: Wallet,
    href: "/app/money/bank",
    areas: ["money", "bank"],
    operation: "banking.account.open",
    signal: (f) => missing(f.bankAccounts, 2.5),
  },
  {
    id: "add-document",
    label: "Add a document",
    icon: FileUp,
    href: "/app/money/documents/new",
    areas: ["money", "out", "documents", "books"],
    operation: "evidence.register",
    signal: (f) =>
      f.expectedBills
        ? { score: 2.5, count: f.expectedBills }
        : f.documents === 0 || f.postings === 0
          ? { score: 2 }
          : none,
  },
  {
    id: "new-invoice",
    label: "New invoice",
    icon: FileText,
    href: "/app/money/invoices/new",
    areas: ["money", "in"],
    operation: "commercial.document.draft",
    // An invoice needs a customer first.
    signal: (f) =>
      f.customers === 0
        ? none
        : f.customers
          ? { score: 1.6 }
          : f.postings === 0
            ? { score: 1.5 }
            : none,
  },
  {
    id: "new-bill",
    label: "Enter a bill",
    icon: FilePlus,
    href: "/app/money/bills/new",
    areas: ["money", "out"],
    operation: "commercial.document.draft",
    signal: (f) => (f.expectedBills ? { score: 2 } : none),
  },
  {
    id: "add-customer",
    label: "Add a customer",
    icon: UserPlus,
    href: "/app/tools/customers",
    areas: ["in"],
    operation: "commercial.party.create",
    signal: (f) => missing(f.customers, 2),
  },
  {
    id: "add-vendor",
    label: "Add a vendor",
    icon: Store,
    href: "/app/tools/vendors",
    areas: ["out"],
    operation: "commercial.party.create",
    signal: (f) => missing(f.vendors, 1.5),
  },
  {
    id: "new-claim",
    label: "New expense claim",
    icon: ReceiptText,
    href: "/app/tools/expense",
    areas: ["out"],
    operation: "expenses.claim.register",
  },
  {
    id: "close-books",
    label: "Close books",
    icon: CalendarCheck,
    href: "/app/tools/close",
    areas: ["books"],
    operation: "close.run.open",
    signal: (f) => waiting(f.periodEnding, 3),
  },
  {
    id: "reports",
    label: "View reports",
    icon: ChartColumn,
    href: "/app/tools/reports",
    areas: ["books"],
  },
  {
    id: "set-up-tax",
    label: "Set up tax",
    icon: BadgePercent,
    href: "/app/tools/tax",
    areas: ["tax", "books"],
    signal: (f) => missing(f.taxRegistrations, 2),
  },
];

export type NewGroup = "customer" | "vendor" | "other";

/** One row of "+ New": what a person can start from any screen. */
export interface NewItem {
  id: string;
  label: string;
  /** Our icon and the colour of its area, the same pair as on the phone. */
  icon: IconName;
  area: AreaName;
  group: NewGroup;
  href: string;
  /** The server operation it leads to; hidden when the person may not. */
  operation?: string;
  /** The address is a form of its own, so each visit to it counts as use. A
   * list that also starts the record only counts when chosen from the menu. */
  form?: boolean;
}

export const NEW_GROUPS: Array<{ id: NewGroup; label: string }> = [
  { id: "customer", label: "Customer" },
  { id: "vendor", label: "Vendor" },
  { id: "other", label: "Other" },
];

const item = (
  group: NewGroup,
  id: string,
  label: string,
  [icon, area]: [IconName, AreaName],
  href: string,
  operation: string,
  form = false,
): NewItem => ({ group, id, label, icon, area, href, operation, form });

const DRAFT = "commercial.document.draft";
const PARTY = "commercial.party.create";

export const NEW_ITEMS: NewItem[] = [
  item(
    "customer",
    "invoice",
    "Invoice",
    ["money-in", "sales"],
    "/app/money/invoices/new",
    DRAFT,
    true,
  ),
  item("customer", "quote", "Quote", ["document", "sales"], "/app/sales/quotes?new=1", DRAFT),
  item(
    "customer",
    "sales-order",
    "Sales order",
    ["tasks", "sales"],
    "/app/tools/sales?new=1",
    "sales.order.create",
  ),
  item(
    "customer",
    "receive-payment",
    "Receive payment",
    ["wallet", "sales"],
    "/app/money/receipts/new",
    "payments.receipt.record",
    true,
  ),
  item(
    "customer",
    "credit-note",
    "Credit note",
    ["receipt", "sales"],
    "/app/sales/credit-notes?new=1",
    DRAFT,
  ),
  item(
    "customer",
    "customer",
    "Customer",
    ["customers", "contacts"],
    "/app/tools/customers?new=1",
    PARTY,
  ),
  item("vendor", "bill", "Bill", ["money-out", "purchases"], "/app/money/bills/new", DRAFT, true),
  item(
    "vendor",
    "expense",
    "Expense",
    ["expenses", "purchases"],
    "/app/purchases/expenses/new",
    "purchases.expense.record",
    true,
  ),
  item(
    "vendor",
    "purchase-order",
    "Purchase order",
    ["procurement", "purchases"],
    "/app/tools/purchases?new=1",
    "procurement.po.create",
  ),
  item(
    "vendor",
    "pay-bills",
    "Pay bills",
    ["payments", "purchases"],
    "/app/money/payments",
    "payments.prepare",
  ),
  item("vendor", "vendor", "Vendor", ["vendors", "contacts"], "/app/tools/vendors?new=1", PARTY),
  item(
    "other",
    "journal-entry",
    "Journal entry",
    ["accounting", "accounting"],
    "/app/tools/accounting?new=journal",
    "journal.post",
  ),
  item(
    "other",
    "item",
    "Item",
    ["package", "items"],
    "/app/tools/items?new=1",
    "commercial.catalog.upsert",
  ),
  item(
    "other",
    "upload-document",
    "Upload document",
    ["upload", "reports"],
    "/app/money/documents/new",
    "evidence.register",
    true,
  ),
];

/** How many "+ New" rows are repeated at the top as Frequent. */
export const FREQUENT_NEW = 3;

/** What a person's use of one row is remembered as. */
export const newTarget = (entry: NewItem): string => (entry.form ? entry.href : `new:${entry.id}`);

/** The rows this person uses most, most used first. Unused rows never show. */
export function frequentNew(items: readonly NewItem[], visits: readonly Visit[]): NewItem[] {
  const uses = new Map<string, number>();
  for (const visit of visits) uses.set(visit.to, (uses.get(visit.to) ?? 0) + 1);
  const count = (entry: NewItem) => uses.get(newTarget(entry)) ?? 0;
  return items
    .filter((entry) => count(entry) > 0)
    .sort((a, b) => count(b) - count(a))
    .slice(0, FREQUENT_NEW);
}
