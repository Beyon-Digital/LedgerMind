//! The standard layout on a phone (ADR-0014): the bottom bar, the Menu in the
//! sections, order and words of `.kiro/specs/standard-layout/design.md`, and
//! "+ New". Only pages and actions with a native screen are listed.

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

/** The Menu. The `tax` section reads "GST" for an India workspace (see
 * `sectionLabel`). Settings is last and also holds the workspace switch. */
export const MENU_SECTIONS: MenuSection[] = [
  {
    id: "home",
    label: "Home",
    items: [item("home-page", "Home", "home", "/home")],
  },
  {
    id: "sales",
    label: "Sales",
    items: [
      item("invoices", "Invoices", "money-in", "/money/incoming"),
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
      item("pay-bills", "Pay bills", "payments", "/payments"),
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
    items: [item("stock", "Stock", "inventory", "/inventory")],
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
      item("journal", "Journal entries", "book", "/journal"),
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
      item("customers", "Customers", "customers", "/sales/customers"),
      item("vendors", "Vendors", "vendors", "/purchases/vendors"),
    ],
  },
  {
    id: "settings",
    label: "Settings",
    items: [
      item("settings", "Settings", "settings", "/settings"),
      item("ai-settings", "AI settings", "shield", "/ask/settings"),
      item("ai-activity", "AI activity", "sparkles", "/ask/activity"),
      item("automations", "Automations", "automation", "/automations"),
      item("audit", "Audit log", "audit", "/audit"),
      item("workspace", "Switch workspace", "workspace", "/workspace"),
    ],
  },
];

export function sectionLabel(section: MenuSection, taxName: string): string {
  return section.id === "tax" ? taxName : section.label;
}

export interface NewGroup {
  id: string;
  label: string;
  items: MobileNavItem[];
}

/** "+ New". `?new=` asks the screen to open its create form. */
export const NEW_GROUPS: NewGroup[] = [
  {
    id: "customer",
    label: "Customer",
    items: [
      item("new-invoice", "Invoice", "document", "/money/invoices/new"),
      item("new-payment", "Receive payment", "money-in", "/money/receipts/new"),
      item("new-customer", "Customer", "customers", "/sales/customers?new=1"),
    ],
  },
  {
    id: "vendor",
    label: "Vendor",
    items: [
      item("new-bill", "Bill", "receipt", "/money/documents/new"),
      item("new-expense", "Expense", "expenses", "/purchases/expenses/new"),
      item(
        "new-purchase-order",
        "Purchase order",
        "procurement",
        "/procurement?new=1",
      ),
      item("new-pay-bills", "Pay bills", "payments", "/payments/prepare"),
      item("new-vendor", "Vendor", "vendors", "/purchases/vendors?new=1"),
    ],
  },
  {
    id: "other",
    label: "Other",
    items: [
      item(
        "new-journal",
        "Journal entry",
        "book",
        "/accounting/accounts?new=journal",
      ),
      item("new-document", "Upload document", "upload", "/money/documents/new"),
    ],
  },
];

/** Screens that name themselves but are in neither the bar nor the Menu. */
const OTHER_SCREENS: MobileNavItem[] = [
  item("history", "Chat history", "message", "/messages"),
  item("expense-new", "Expense", "expenses", "/purchases/expenses/new"),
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
