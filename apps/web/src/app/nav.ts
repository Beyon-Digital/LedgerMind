import type { IconName } from "@finops/icons";

export interface NavEntry {
  id: string;
  label: string;
  href: string;
  icon: IconName;
}

export interface NavGroup {
  id: string;
  label: string;
  items: NavEntry[];
}

/** Live-route navigation — grouped per the Figma mobile drawer
 * (WORKSPACE / MONEY IN / MONEY OUT / CONTROL). The desktop sidebar uses
 * the same grouping so every live route stays reachable on both form
 * factors (documented deviation: Figma desktop shows a flat 8-item
 * sample nav). */
export const NAV_GROUPS: NavGroup[] = [
  {
    id: "workspace",
    label: "Workspace",
    items: [
      { id: "overview", label: "Overview", href: "/app/overview", icon: "home" },
      { id: "inbox", label: "Inbox", href: "/app/inbox", icon: "inbox" },
      { id: "messages", label: "Messages", href: "/app/messages", icon: "message" },
    ],
  },
  {
    id: "money-in",
    label: "Money in",
    items: [
      { id: "sales", label: "Sales", href: "/app/sales/invoices", icon: "receipt" },
      { id: "customers", label: "Customers", href: "/app/sales/customers", icon: "users" },
    ],
  },
  {
    id: "money-out",
    label: "Money out",
    items: [
      { id: "bills", label: "Bills", href: "/app/money/bills", icon: "receipt" },
      {
        id: "add-document",
        label: "Add document",
        href: "/app/money/documents/new",
        icon: "upload",
      },
      { id: "expenses", label: "Expenses", href: "/app/tools/expense", icon: "wallet" },
      { id: "evidence", label: "Evidence", href: "/app/money/evidence", icon: "file" },
      { id: "vendors", label: "Vendors", href: "/app/purchases/vendors", icon: "users" },
    ],
  },
  {
    id: "control",
    label: "Control",
    items: [
      { id: "banking", label: "Banking", href: "/app/banking", icon: "bank" },
      { id: "accounting", label: "Accounting", href: "/app/accounting/accounts", icon: "book" },
      { id: "inventory", label: "Inventory", href: "/app/inventory", icon: "package" },
      { id: "reports", label: "Reports", href: "/app/reports", icon: "chart" },
      { id: "documents", label: "Documents", href: "/app/documents", icon: "file" },
      { id: "automations", label: "Automations", href: "/app/automations", icon: "automation" },
    ],
  },
];

export function isActive(path: string, href: string): boolean {
  return path === href || path.startsWith(`${href}/`);
}

/** The nav entry matching the current path (longest href wins). */
export function activeNavEntry(path: string): NavEntry | undefined {
  if (path === "/app/settings")
    return { id: "settings", label: "Settings", href: "/app/settings", icon: "settings" };
  if (path === "/app/copilot")
    return { id: "copilot", label: "Copilot", href: "/app/copilot", icon: "sparkles" };
  return NAV_GROUPS.flatMap((group) => group.items)
    .filter((item) => isActive(path, item.href))
    .sort((a, b) => b.href.length - a.href.length)[0];
}
