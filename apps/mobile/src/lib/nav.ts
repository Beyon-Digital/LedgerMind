//! The standard layout on a phone (ADR-0014): the bottom bar, the Menu in the
//! sections, order and words of `.kiro/specs/standard-layout/design.md` (the
//! web's table is `apps/web/src/app/nav.ts`), and "+ New".

import type { AreaName } from "@finops/design-tokens";
import type { IconName } from "@finops/icons";

export interface MobileNavItem {
  id: string;
  label: string;
  icon: IconName;
  route: string;
}

/** The bottom bar. "new" opens a sheet and is never a place. */
export const DESTINATIONS: MobileNavItem[] = [
  { id: "home", label: "Home", icon: "home", route: "/home" },
  { id: "tasks", label: "Inbox", icon: "inbox", route: "/tasks" },
  { id: "new", label: "New", icon: "plus", route: "/new" },
  { id: "ask", label: "Copilot", icon: "ask", route: "/ask" },
  { id: "menu", label: "Menu", icon: "menu", route: "/menu" },
];

export interface MenuSection {
  id: string;
  label: string;
  items: MobileNavItem[];
}

const item = (
  id: string,
  label: string,
  icon: IconName,
  route: string,
): MobileNavItem => ({ id, label, icon, route });

/** The Menu. It never repeats a place the bottom bar already has, so there is
 * no Home here. The `tax` section reads "GST" for an India workspace (see
 * `sectionLabel`). Settings is last and also holds the workspace switch. */
export const MENU_SECTIONS: MenuSection[] = [
  {
    id: "sales",
    label: "Sales",
    items: [
      item("invoices", "Invoices", "money-in", "/money/incoming"),
      item("quotes", "Quotes", "document", "/sales/quotes"),
      item("sales-orders", "Sales orders", "tasks", "/sales/orders"),
      item(
        "payments-received",
        "Payments received",
        "wallet",
        "/sales/payments",
      ),
      item("credit-notes", "Credit notes", "receipt", "/sales/credit-notes"),
      item("projects", "Projects", "projects", "/projects"),
    ],
  },
  {
    id: "purchases",
    label: "Purchases",
    items: [
      item("bills", "Bills", "money-out", "/money/bills"),
      item("expenses", "Expenses", "expenses", "/tools/expense"),
      item("purchase-orders", "Purchase orders", "procurement", "/procurement"),
      item("payments-made", "Payments made", "send", "/purchases/payments"),
      item("pay-bills", "Pay bills", "payments", "/payments"),
      item(
        "vendor-credits",
        "Vendor credits",
        "refresh",
        "/purchases/vendor-credits",
      ),
      item("documents", "Documents", "documents", "/money/evidence"),
    ],
  },
  {
    id: "banking",
    label: "Banking",
    items: [
      item("accounts", "Accounts", "bank", "/banking"),
      item("to-review", "To review", "filter", "/banking/review"),
      item("reconcile", "Reconcile", "link", "/banking/session"),
    ],
  },
  {
    id: "items",
    label: "Items",
    items: [
      item("items", "Items", "package", "/items"),
      item("stock", "Stock", "inventory", "/inventory"),
      item("warehouses", "Warehouses", "workspace", "/inventory/warehouses"),
    ],
  },
  {
    id: "reports",
    label: "Reports",
    items: [
      item("reports", "Reports", "reports", "/reports"),
      item("forecast", "Cash flow forecast", "treasury", "/treasury"),
      item("group", "Group reporting", "group", "/group"),
    ],
  },
  {
    id: "accounting",
    label: "Accounting",
    items: [
      item("chart", "Chart of accounts", "accounting", "/accounting/accounts"),
      item("journal", "Journal entries", "file", "/journal"),
      item("close", "Close books", "close-period", "/close"),
      item("assets", "Fixed assets", "assets", "/assets"),
    ],
  },
  {
    id: "tax",
    label: "Tax",
    items: [item("tax", "Returns and Tax setup", "tax", "/tax")],
  },
  {
    id: "contacts",
    label: "Contacts",
    items: [
      item("contacts", "All", "book", "/contacts"),
      item("customers", "Customers", "customers", "/sales/customers"),
      item("vendors", "Vendors", "vendors", "/purchases/vendors"),
    ],
  },
  {
    id: "settings",
    label: "Settings",
    items: [
      item("settings", "Settings", "settings", "/settings"),
      item("team", "Team", "users", "/settings/team"),
      item("ai-settings", "AI settings", "shield", "/ask/settings"),
      item("ai-activity", "AI activity", "sparkles", "/ask/activity"),
      item("automations", "Automations", "automation", "/automations"),
      item("email-in", "Email-in", "mail", "/settings/email-in"),
      item("audit", "Audit log", "audit", "/audit"),
    ],
  },
];

export function sectionLabel(section: MenuSection, taxName: string): string {
  return section.id === "tax" ? taxName : section.label;
}

/** One row of "+ New". */
export interface NewItem {
  id: string;
  label: string;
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

/** Each row's picture, by id. */
const LOOKS: Record<string, { icon: IconName; area: AreaName }> = {
  "new-invoice": { icon: "money-in", area: "sales" },
  "new-quote": { icon: "document", area: "sales" },
  "new-sales-order": { icon: "tasks", area: "sales" },
  "new-payment": { icon: "wallet", area: "sales" },
  "new-credit-note": { icon: "receipt", area: "sales" },
  "new-customer": { icon: "customers", area: "contacts" },
  "new-bill": { icon: "money-out", area: "purchases" },
  "new-expense": { icon: "expenses", area: "purchases" },
  "new-purchase-order": { icon: "procurement", area: "purchases" },
  "new-pay-bills": { icon: "payments", area: "purchases" },
  "new-vendor": { icon: "vendors", area: "contacts" },
  "new-journal": { icon: "accounting", area: "accounting" },
  "new-item": { icon: "package", area: "items" },
  "new-document": { icon: "upload", area: "reports" },
};

const DRAFT = "commercial.document.draft";
const PARTY = "commercial.party.create";

/** "+ New": the web's rows, groups and order. `?new=` asks the screen to open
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
        "Receive payment",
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

/** Screens that name themselves but are in neither the bar nor the Menu. */
const OTHER_SCREENS: MobileNavItem[] = [
  item("workspace", "Switch workspace", "arrow", "/workspace"),
  item("history", "Chat history", "message", "/messages"),
  item("today", "Today", "success", "/today"),
  item("create", "New", "plus", "/create"),
  item("chats", "Chats", "message", "/chats"),
  item("expense-new", "Expense", "expenses", "/purchases/expenses/new"),
  item("bill-new", "Bill", "money-out", "/purchases/bills/new"),
  item("turnaround", "Turnaround", "clock", "/inventory/turnaround"),
  item("join", "Join a workspace", "link", "/join"),
  // Shown in Menu only to a person who belongs to an accounting firm.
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
  if (under("/messages")) return "ask";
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
