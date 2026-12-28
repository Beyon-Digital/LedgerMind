//! The standard layout on a phone (ADR-0014): the bottom bar, More in the
//! sections and words of `.kiro/specs/standard-layout/design.md` (the web's
//! table is `apps/web/src/app/nav.ts`), and Add.

import type { AreaName } from "@finops/design-tokens";
import type { IconName } from "@finops/icons";

export interface MobileNavItem {
  id: string;
  label: string;
  icon: IconName;
  route: string;
}

/** The bottom bar, each with its name shown. "new" opens a sheet and is never a
 * place; the ids and routes are older than the names Add and More. */
export const DESTINATIONS: MobileNavItem[] = [
  { id: "home", label: "Home", icon: "home", route: "/home" },
  { id: "tasks", label: "Inbox", icon: "inbox", route: "/tasks" },
  { id: "new", label: "Add", icon: "plus", route: "/new" },
  { id: "ask", label: "Copilot", icon: "ask", route: "/ask" },
  { id: "menu", label: "More", icon: "menu", route: "/menu" },
];

/** A page in More: what it is for, in words that need no accounting. */
export interface MenuItem extends MobileNavItem {
  about: string;
  /** What More calls it where its own name says too little there ("All"). */
  name?: string;
}

export interface MenuSection {
  id: AreaName;
  label: string;
  items: MenuItem[];
}

const item = (
  id: string,
  label: string,
  icon: IconName,
  route: string,
): MobileNavItem => ({ id, label, icon, route });

const place = (
  id: string,
  label: string,
  icon: IconName,
  route: string,
  about: string,
  name?: string,
): MenuItem => ({ id, label, icon, route, about, ...(name ? { name } : {}) });

/** Every page of More, in the web's sections and order. It never repeats a place
 * the bottom bar already has, so there is no Home here. The `tax` section reads
 * "GST" for an India workspace (see `sectionLabel`). */
export const MENU_SECTIONS: MenuSection[] = [
  {
    id: "sales",
    label: "Sales",
    items: [
      place(
        "invoices",
        "Invoices",
        "money-in",
        "/money/incoming",
        "What you ask customers to pay",
      ),
      place(
        "quotes",
        "Quotes",
        "document",
        "/sales/quotes",
        "Prices you offer before a sale",
      ),
      place(
        "sales-orders",
        "Sales orders",
        "tasks",
        "/sales/orders",
        "What customers have ordered",
      ),
      place(
        "payments-received",
        "Payments received",
        "wallet",
        "/sales/payments",
        "Money customers have paid you",
      ),
      place(
        "credit-notes",
        "Credit notes",
        "receipt",
        "/sales/credit-notes",
        "Money you take off an invoice or give back",
      ),
      place(
        "projects",
        "Projects",
        "projects",
        "/projects",
        "Time, income and costs for each job",
      ),
    ],
  },
  {
    id: "purchases",
    label: "Purchases",
    items: [
      place(
        "bills",
        "Bills",
        "money-out",
        "/money/bills",
        "What you have to pay",
      ),
      place(
        "expenses",
        "Expenses",
        "expenses",
        "/expenses",
        "Costs your team paid and claims back",
      ),
      place(
        "purchase-orders",
        "Purchase orders",
        "procurement",
        "/procurement",
        "What you have ordered from vendors",
      ),
      place(
        "payments-made",
        "Payments made",
        "send",
        "/purchases/payments",
        "Money you have paid out",
      ),
      place(
        "pay-bills",
        "Pay bills",
        "payments",
        "/payments",
        "Pay one bill or several together",
      ),
      place(
        "vendor-credits",
        "Vendor credits",
        "refresh",
        "/purchases/vendor-credits",
        "Money a vendor owes back to you",
      ),
      place(
        "documents",
        "Documents",
        "documents",
        "/money/evidence",
        "Every receipt and file you added",
      ),
    ],
  },
  {
    id: "banking",
    label: "Banking",
    items: [
      place(
        "accounts",
        "Accounts",
        "bank",
        "/banking",
        "Your bank accounts and balances",
      ),
      place(
        "to-review",
        "To review",
        "filter",
        "/banking/review",
        "Say what each bank payment was for",
        "Sort payments",
      ),
      place(
        "reconcile",
        "Reconcile",
        "link",
        "/banking/session",
        "Check the books against a statement",
      ),
    ],
  },
  {
    id: "items",
    label: "Items",
    items: [
      place(
        "items",
        "Items",
        "package",
        "/items",
        "What you buy and sell, with prices",
      ),
      place(
        "stock",
        "Stock",
        "inventory",
        "/inventory",
        "How much you have left",
      ),
      place(
        "warehouses",
        "Warehouses",
        "workspace",
        "/inventory/warehouses",
        "Where you keep your stock",
      ),
    ],
  },
  {
    id: "reports",
    label: "Reports",
    items: [
      place(
        "reports",
        "Reports",
        "reports",
        "/reports",
        "Profit and loss, balance sheet and more",
      ),
      place(
        "forecast",
        "Cash flow forecast",
        "treasury",
        "/treasury",
        "Money you expect in and out",
      ),
      place(
        "group",
        "Group reporting",
        "group",
        "/group",
        "Several companies added together",
      ),
    ],
  },
  {
    id: "accounting",
    label: "Accounting",
    items: [
      place(
        "chart",
        "Chart of accounts",
        "accounting",
        "/accounting/accounts",
        "The headings your money is filed under",
      ),
      place(
        "journal",
        "Journal entries",
        "file",
        "/journal",
        "Every entry in the books",
      ),
      place(
        "close",
        "Close books",
        "close-period",
        "/close",
        "Lock a finished month",
      ),
      place(
        "assets",
        "Fixed assets",
        "assets",
        "/assets",
        "Things you own and what they are worth",
      ),
    ],
  },
  {
    id: "tax",
    label: "Tax",
    items: [
      place(
        "tax",
        "Returns and Tax setup",
        "tax",
        "/tax",
        "Returns, registrations and rates",
      ),
    ],
  },
  {
    id: "contacts",
    label: "Contacts",
    items: [
      place(
        "contacts",
        "All",
        "book",
        "/contacts",
        "Customers and vendors together",
        "All contacts",
      ),
      place(
        "customers",
        "Customers",
        "customers",
        "/sales/customers",
        "People who buy from you",
      ),
      place(
        "vendors",
        "Vendors",
        "vendors",
        "/purchases/vendors",
        "People you buy from",
      ),
    ],
  },
  {
    id: "settings",
    label: "Settings",
    items: [
      place(
        "settings",
        "Settings",
        "settings",
        "/settings",
        "Company details, appearance and app lock",
        "Business settings",
      ),
      place(
        "team",
        "Team",
        "users",
        "/settings/team",
        "Who can use this workspace",
      ),
      place(
        "ai-settings",
        "AI settings",
        "shield",
        "/ask/settings",
        "What Copilot may do by itself",
      ),
      place(
        "ai-activity",
        "AI activity",
        "sparkles",
        "/ask/activity",
        "What Copilot has done",
      ),
      place(
        "automations",
        "Automations",
        "automation",
        "/automations",
        "Jobs that run by themselves",
      ),
      place(
        "email-in",
        "Email-in",
        "mail",
        "/settings/email-in",
        "Send documents in by email",
      ),
      place(
        "audit",
        "Audit log",
        "audit",
        "/audit",
        "Who changed what, and when",
      ),
    ],
  },
];

/** One row of More, in the order a business owner looks for things. */
export interface MoreRow {
  id: AreaName;
  icon: IconName;
  /** A few of the pages inside, by name. */
  about: string;
  /** The section's own start page, where it has one. */
  start?: string;
}

export const MORE_ROWS: MoreRow[] = [
  {
    id: "sales",
    icon: "money-in",
    about: "Invoices, quotes, payments received",
  },
  { id: "purchases", icon: "money-out", about: "Bills, expenses, documents" },
  {
    id: "banking",
    icon: "bank",
    about: "Accounts, statements, payments to sort",
    start: "/banking",
  },
  {
    id: "tax",
    icon: "tax",
    about: "Returns, registrations and rates",
    start: "/tax",
  },
  { id: "contacts", icon: "book", about: "Customers and vendors" },
  { id: "items", icon: "package", about: "Products, services and stock" },
  { id: "reports", icon: "reports", about: "Profit and loss, cash forecast" },
  {
    id: "accounting",
    icon: "accounting",
    about: "Accounts, journal, closing a month",
  },
  { id: "settings", icon: "settings", about: "Business, team, Copilot" },
];

/** Pages inside a section's own start page. They have no row in More, so "Find a
 * page" is told about them here. */
export const INNER_PAGES: Partial<
  Record<AreaName, (MenuItem & { indiaOnly?: true })[]>
> = {
  banking: [
    place(
      "bank-import",
      "Add a bank statement",
      "upload",
      "/banking/import",
      "PDF, photo, Excel or CSV",
    ),
  ],
  tax: [
    {
      ...place(
        "tax-prepare",
        "Prepare GST",
        "tax",
        "/tax/prepare",
        "This month’s GST",
      ),
      indiaOnly: true,
    },
    {
      ...place(
        "tax-returns",
        "GST returns",
        "calendar",
        "/tax/returns",
        "Due and filed",
      ),
      indiaOnly: true,
    },
    place(
      "tax-registrations",
      "Tax registrations",
      "shield",
      "/tax/registrations",
      "Your tax numbers",
    ),
    place(
      "tax-rules",
      "Tax rules",
      "book",
      "/tax/rules",
      "Rates and forms in use",
    ),
  ],
};

export function sectionLabel(section: MenuSection, taxName: string): string {
  return section.id === "tax" ? taxName : section.label;
}

/** One row of Add. */
export interface NewItem {
  id: string;
  label: string;
  /** What it is for, so a bill is never taken for an expense. */
  about: string;
  route: string;
  /** The server operation it leads to; hidden when the person may not. */
  operation: string;
  icon: IconName;
  /** The part of the business it belongs to, which colours its icon. */
  area: AreaName;
}

export interface NewGroup {
  id: string;
  label: string;
  items: NewItem[];
}

const create = (
  id: string,
  label: string,
  route: string,
  operation: string,
): NewItem => ({ id, label, route, operation, ...LOOKS[id]! });

/** Each row's picture and purpose, by id. */
const LOOKS: Record<string, { icon: IconName; area: AreaName; about: string }> =
  {
    "new-invoice": {
      icon: "money-in",
      area: "sales",
      about: "Ask a customer to pay",
    },
    "new-quote": { icon: "document", area: "sales", about: "Offer a price" },
    "new-sales-order": {
      icon: "tasks",
      area: "sales",
      about: "Note what a customer ordered",
    },
    "new-payment": {
      icon: "wallet",
      area: "sales",
      about: "Money from a customer",
    },
    "new-credit-note": {
      icon: "receipt",
      area: "sales",
      about: "Take money off an invoice",
    },
    "new-customer": {
      icon: "customers",
      area: "contacts",
      about: "Someone who buys from you",
    },
    "new-bill": {
      icon: "money-out",
      area: "purchases",
      about: "Something to pay later",
    },
    "new-expense": {
      icon: "expenses",
      area: "purchases",
      about: "Something already paid",
    },
    "new-purchase-order": {
      icon: "procurement",
      area: "purchases",
      about: "Order from a vendor",
    },
    "new-pay-bills": {
      icon: "payments",
      area: "purchases",
      about: "Pay one or several",
    },
    "new-vendor": {
      icon: "vendors",
      area: "contacts",
      about: "Someone you buy from",
    },
    "new-journal": {
      icon: "accounting",
      area: "accounting",
      about: "An entry straight into the books",
    },
    "new-item": {
      icon: "package",
      area: "items",
      about: "A product or service",
    },
    "new-document": {
      icon: "upload",
      area: "reports",
      about: "Bills, receipts, bank statements",
    },
  };

const DRAFT = "commercial.document.draft";
const PARTY = "commercial.party.create";

/** Every row of Add: the web's rows, groups and order. `?new=` asks the screen to open
 * its create form. */
export const NEW_GROUPS: NewGroup[] = [
  {
    id: "customer",
    label: "Customer",
    items: [
      create("new-invoice", "Invoice", "/money/invoices/new", DRAFT),
      create("new-quote", "Quote", "/sales/quotes/new", DRAFT),
      create(
        "new-sales-order",
        "Sales order",
        "/sales/orders/new",
        "sales.order.create",
      ),
      create(
        "new-payment",
        "Payment received",
        "/money/receipts/new",
        "payments.receipt.record",
      ),
      create(
        "new-credit-note",
        "Credit note",
        "/sales/credit-notes/new",
        DRAFT,
      ),
      create("new-customer", "Customer", "/sales/customers?new=1", PARTY),
    ],
  },
  {
    id: "vendor",
    label: "Vendor",
    items: [
      create("new-bill", "Bill", "/purchases/bills/new", DRAFT),
      create(
        "new-expense",
        "Expense",
        "/purchases/expenses/new",
        "purchases.expense.record",
      ),
      create(
        "new-purchase-order",
        "Purchase order",
        "/purchases/orders/new",
        "procurement.po.create",
      ),
      create("new-pay-bills", "Pay bills", "/payments", "payments.prepare"),
      create("new-vendor", "Vendor", "/purchases/vendors?new=1", PARTY),
    ],
  },
  {
    id: "other",
    label: "Other",
    items: [
      create(
        "new-journal",
        "Journal entry",
        "/accounting/accounts?new=journal",
        "journal.post",
      ),
      create("new-item", "Item", "/items/new", "commercial.catalog.upsert"),
      create(
        "new-document",
        "Upload document",
        "/money/documents/new",
        "evidence.register",
      ),
    ],
  },
];

/** Add's one large action: whatever it is, a photo or a file of it will do. */
export const SCAN_ID = "new-document";

/** What Add offers first, until the person's own habits say otherwise. */
export const COMMON_NEW = [
  "new-invoice",
  "new-bill",
  "new-expense",
  "new-payment",
  "new-customer",
];

/** Screens that name themselves but are in neither the bar nor More. */
const OTHER_SCREENS: MobileNavItem[] = [
  item("workspace", "Switch workspace", "arrow", "/workspace"),
  item("today", "Today", "success", "/today"),
  item("create", "Add", "plus", "/create"),
  item("chats", "Chats", "message", "/chats"),
  item("claim", "Expense claim", "expenses", "/tools/expense"),
  item("expense-new", "Expense", "expenses", "/purchases/expenses/new"),
  item("bill-new", "Bill", "money-out", "/purchases/bills/new"),
  item("turnaround", "Turnaround", "clock", "/inventory/turnaround"),
  item("join", "Join a workspace", "link", "/join"),
  // Shown in More only to a person who belongs to an accounting firm.
  item("firm-clients", "Clients", "customers", "/firm"),
  item("firm-join", "Join a firm", "link", "/firm/join"),
  item("outcome", "Checking the outcome", "clock", "/recovery/unknown"),
  item(
    "period-blocked",
    "This month is locked",
    "close-period",
    "/recovery/period-blocked",
  ),
];

const CATALOG: MobileNavItem[] = [
  ...DESTINATIONS,
  ...MENU_SECTIONS.flatMap((s) => s.items),
  ...OTHER_SCREENS,
];

/** Route → the bottom-bar tab it belongs under. */
export function activeDestination(pathname: string): string {
  if (pathname === "/" || pathname === "/index") return "home";
  const under = (route: string) =>
    pathname === route || pathname.startsWith(`${route}/`);
  for (const d of DESTINATIONS) if (under(d.route)) return d.id;
  if (under("/chats")) return "ask";
  return MENU_SECTIONS.some((s) => s.items.some((i) => under(i.route)))
    ? "menu"
    : "";
}

/** The catalog entry a route belongs to (longest route wins), so a record
 * page counts for the page it was opened from. */
export function navEntryFor(pathname: string): MobileNavItem | undefined {
  return CATALOG.filter(
    (i) => pathname === i.route || pathname.startsWith(`${i.route}/`),
  ).sort((a, b) => b.route.length - a.route.length)[0];
}

export function navLabelFor(pathname: string): string {
  return navEntryFor(pathname)?.label ?? "LedgerMind";
}
