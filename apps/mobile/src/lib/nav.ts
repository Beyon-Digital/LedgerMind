import type { IconName } from "@finops/icons";

export interface MobileNavItem {
  id: string;
  label: string;
  icon: IconName;
  route: string;
}

/** v2.0.1 information architecture — four persistent destinations in the
 * bottom tab bar (handoff §5: "bottom navigation on workspace screens").
 * Expert surfaces sit behind the More screen, matching the web shell. */
export const DESTINATIONS: MobileNavItem[] = [
  { id: "home", label: "Home", icon: "home", route: "/home" },
  { id: "tasks", label: "Tasks", icon: "tasks", route: "/tasks" },
  { id: "money", label: "Money", icon: "money", route: "/money" },
  { id: "ask", label: "Ask", icon: "ask", route: "/ask" },
];

export interface MobileToolEntry extends MobileNavItem {
  blurb: string;
  group: "money" | "records" | "control" | "people";
}

/** More-tools hub — same grouping as the web shell; routes point at the
 * live native screens. */
export const TOOL_ENTRIES: MobileToolEntry[] = [
  {
    id: "incoming",
    label: "Money coming in",
    icon: "arrow",
    route: "/money/incoming",
    blurb: "Invoices and receipts",
    group: "money",
  },
  {
    id: "outgoing",
    label: "Money going out",
    icon: "money",
    route: "/money/bills",
    blurb: "Bills and expenses",
    group: "money",
  },
  {
    id: "expenses",
    label: "Expenses",
    icon: "money",
    route: "/tools/expense",
    blurb: "Submit and track claims",
    group: "money",
  },
  {
    id: "bank",
    label: "Bank activity",
    icon: "bank",
    route: "/banking",
    blurb: "Imported transactions and matching",
    group: "money",
  },
  {
    id: "payments",
    label: "Payments",
    icon: "money",
    route: "/payments",
    blurb: "Prepare, approve and release transfers",
    group: "money",
  },
  {
    id: "accounting",
    label: "Accounting",
    icon: "book",
    route: "/accounting/accounts",
    blurb: "Chart of accounts and journal",
    group: "records",
  },
  {
    id: "reports",
    label: "Reports",
    icon: "chart",
    route: "/reports",
    blurb: "Business reports",
    group: "records",
  },
  {
    id: "procurement",
    label: "Procurement",
    icon: "package",
    route: "/procurement",
    blurb: "Purchase requests and order flow",
    group: "records",
  },
  {
    id: "projects",
    label: "Projects",
    icon: "trend",
    route: "/projects",
    blurb: "Project profitability and time",
    group: "records",
  },
  {
    id: "assets",
    label: "Assets",
    icon: "shield",
    route: "/assets",
    blurb: "Fixed assets and depreciation schedules",
    group: "records",
  },
  {
    id: "inventory",
    label: "Inventory",
    icon: "package",
    route: "/inventory",
    blurb: "Stock and item costs",
    group: "records",
  },
  {
    id: "documents",
    label: "Documents",
    icon: "document",
    route: "/money/evidence",
    blurb: "Source vault and extraction review",
    group: "records",
  },
  {
    id: "close",
    label: "Close the month",
    icon: "check",
    route: "/close",
    blurb: "Period checklist, blockers and close preview",
    group: "records",
  },
  {
    id: "tax",
    label: "Tax",
    icon: "document",
    route: "/tax",
    blurb: "Tax readiness and filings",
    group: "control",
  },
  {
    id: "treasury",
    label: "Cash ahead",
    icon: "trend",
    route: "/treasury",
    blurb: "Forecast, runway and treasury positions",
    group: "control",
  },
  {
    id: "group",
    label: "Group reporting",
    icon: "users",
    route: "/group",
    blurb: "Consolidated view across entities",
    group: "control",
  },
  {
    id: "audit",
    label: "Audit",
    icon: "shield",
    route: "/audit",
    blurb: "Auditor workspace — evidence and trail",
    group: "control",
  },
  {
    id: "automations",
    label: "Automations",
    icon: "automation",
    route: "/automations",
    blurb: "Rules and agent review",
    group: "control",
  },
  {
    id: "history",
    label: "Chat history",
    icon: "mail",
    route: "/messages",
    blurb: "Earlier conversations",
    group: "people",
  },
  {
    id: "customers",
    label: "Customers",
    icon: "users",
    route: "/sales/customers",
    blurb: "People who pay you",
    group: "people",
  },
  {
    id: "vendors",
    label: "Vendors",
    icon: "users",
    route: "/purchases/vendors",
    blurb: "People you pay",
    group: "people",
  },
];

export const SECONDARY_ENTRIES: MobileNavItem[] = [
  { id: "more", label: "More", icon: "menu", route: "/more" },
  {
    id: "workspace",
    label: "Switch workspace",
    icon: "refresh",
    route: "/workspace",
  },
  { id: "settings", label: "Settings", icon: "settings", route: "/settings" },
];

export const TOOL_GROUPS: Array<{
  id: MobileToolEntry["group"];
  label: string;
}> = [
  { id: "money", label: "Money" },
  { id: "records", label: "Records" },
  { id: "control", label: "Control" },
  { id: "people", label: "People" },
];

/** Route → the bottom-tab destination it highlights. Money and Ask
 * sub-surfaces highlight their parent tab; everything else falls back to
 * "home" only when no prefix matches. */
export function activeDestination(pathname: string): string {
  if (pathname === "/" || pathname === "/index") return "home";
  for (const d of DESTINATIONS) {
    if (pathname === d.route || pathname.startsWith(`${d.route}/`)) return d.id;
  }
  if (
    pathname.startsWith("/sales") ||
    pathname.startsWith("/purchases") ||
    pathname.startsWith("/tools") ||
    pathname === "/banking"
  )
    return "money";
  if (pathname === "/messages" || pathname.startsWith("/messages"))
    return "ask";
  return "";
}

export function navLabelFor(pathname: string): string {
  const all = [...DESTINATIONS, ...SECONDARY_ENTRIES, ...TOOL_ENTRIES];
  const hit = all
    .filter((i) => pathname === i.route || pathname.startsWith(`${i.route}/`))
    .sort((a, b) => b.route.length - a.route.length)[0];
  return hit?.label ?? "LedgerMind";
}
