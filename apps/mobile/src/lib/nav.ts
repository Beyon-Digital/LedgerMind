import type { IconName } from "@finops/icons";

export interface MobileNavItem {
  id: string;
  label: string;
  icon: IconName;
  route: string;
}

export interface MobileNavGroup {
  id: string;
  label?: string;
  items: MobileNavItem[];
}

/** Same grouped nav the web drawer uses — WORKSPACE / MONEY IN / MONEY OUT /
 * CONTROL + the Copilot/Settings tail (documented deviation vs desktop
 * Figma's flat sample). */
export const NAV_GROUPS: MobileNavGroup[] = [
  {
    id: "workspace",
    label: "Workspace",
    items: [
      { id: "overview", label: "Overview", icon: "home", route: "/overview" },
      { id: "inbox", label: "Inbox", icon: "inbox", route: "/inbox" },
      {
        id: "messages",
        label: "Messages",
        icon: "message",
        route: "/messages",
      },
    ],
  },
  {
    id: "money-in",
    label: "Money in",
    items: [
      {
        id: "invoices",
        label: "Sales",
        icon: "receipt",
        route: "/sales/invoices",
      },
      {
        id: "customers",
        label: "Customers",
        icon: "users",
        route: "/sales/customers",
      },
    ],
  },
  {
    id: "money-out",
    label: "Money out",
    items: [
      { id: "bills", label: "Bills", icon: "receipt", route: "/money/bills" },
      {
        id: "add-document",
        label: "Add document",
        icon: "upload",
        route: "/money/documents/new",
      },
      {
        id: "expenses",
        label: "Expenses",
        icon: "wallet",
        route: "/tools/expense",
      },
      {
        id: "evidence",
        label: "Evidence",
        icon: "file",
        route: "/money/evidence",
      },
      {
        id: "vendors",
        label: "Vendors",
        icon: "users",
        route: "/purchases/vendors",
      },
    ],
  },
  {
    id: "control",
    label: "Control",
    items: [
      { id: "banking", label: "Banking", icon: "bank", route: "/banking" },
      {
        id: "accounting",
        label: "Accounting",
        icon: "book",
        route: "/accounting/accounts",
      },
      {
        id: "inventory",
        label: "Inventory",
        icon: "package",
        route: "/inventory",
      },
      { id: "reports", label: "Reports", icon: "chart", route: "/reports" },
      {
        id: "documents",
        label: "Documents",
        icon: "file",
        route: "/documents",
      },
      {
        id: "automations",
        label: "Automations",
        icon: "automation",
        route: "/automations",
      },
    ],
  },
];

export const TAIL_ITEMS: MobileNavItem[] = [
  { id: "copilot", label: "Copilot", icon: "sparkles", route: "/copilot" },
  { id: "settings", label: "Settings", icon: "settings", route: "/settings" },
];

/** Route → the nav item it should highlight (settings/copilot use the tail). */
export function activeNavId(pathname: string): string {
  const all = NAV_GROUPS.flatMap((g) => g.items).concat(TAIL_ITEMS);
  // Longest prefix wins — /accounting/accounts/1000 highlights "accounting".
  let best = "overview";
  let bestLen = 0;
  for (const item of all) {
    if (pathname === item.route || pathname.startsWith(`${item.route}/`)) {
      if (item.route.length > bestLen) {
        best = item.id;
        bestLen = item.route.length;
      }
    }
  }
  return best;
}

export function navLabelFor(id: string): string {
  const all = NAV_GROUPS.flatMap((g) => g.items).concat(TAIL_ITEMS);
  return all.find((i) => i.id === id)?.label ?? "LedgerMind";
}
