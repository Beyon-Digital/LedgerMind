import type { IconName } from "@finops/icons";

export interface MobileNavItem {
  id: string;
  label: string;
  icon: IconName;
  route: string;
  /** Optional extra route prefix that also highlights this item (e.g.
   * detail/sub-screens under a different root than the landing route). */
  matchPrefix?: string;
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
        label: "Money coming in",
        icon: "receipt",
        route: "/money/incoming",
        matchPrefix: "/money/",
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
      {
        id: "bills",
        label: "Purchases",
        icon: "wallet",
        route: "/purchases/bills",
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
    const match =
      pathname === item.route ||
      pathname.startsWith(`${item.route}/`) ||
      (item.matchPrefix != null && pathname.startsWith(item.matchPrefix));
    if (match) {
      const len =
        item.matchPrefix != null ? item.matchPrefix.length : item.route.length;
      if (len > bestLen) {
        best = item.id;
        bestLen = len;
      }
    }
  }
  return best;
}

export function navLabelFor(id: string): string {
  const all = NAV_GROUPS.flatMap((g) => g.items).concat(TAIL_ITEMS);
  return all.find((i) => i.id === id)?.label ?? "LedgerMind";
}
