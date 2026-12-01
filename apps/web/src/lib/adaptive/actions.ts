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
  Zap,
  type LucideIcon,
} from "lucide-react";

import type { Facts } from "./store";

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
    label: "Record receipt",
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
    label: "Close the period",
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
  {
    id: "automations",
    label: "Automatic AI tasks",
    icon: Zap,
    href: "/app/tools/automations",
    areas: ["ai"],
    operation: "agent.automation.register",
  },
];
