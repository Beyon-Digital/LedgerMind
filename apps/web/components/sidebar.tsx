"use client";

/**
 * Sidebar — the left navigation rail of the Dashboard_Layout.
 *
 * Anchored to the left viewport edge at a constant 240px width (`w-60`) and
 * fixed in position (`fixed left-0 top-0 h-screen`) so it stays fully visible
 * while the main content region scrolls (Requirements 3.1, 3.3, 3.5). The width
 * never changes regardless of the main region's content or width.
 *
 * Task 16.1 wiring:
 * - The `Context_Switcher` is mounted top-left of the sidebar (directly under
 *   the brand), populated with one entry per `Tenant_Mapping` in the session
 *   (Req 5.1). When no session/mappings are present it renders nothing.
 * - Navigation uses `next/link`, so moving between the Ledger / Accounts /
 *   Reconciliation / Documents / Messages views is client-side with no full
 *   global page reload (Req 15.3). Every real dashboard route is listed so no
 *   view is orphaned.
 * - The active route is highlighted with the `accent` color, reserving accent
 *   for active/primary states; semantic status colors (ok/danger/warn) are not
 *   used here (Req 15.4).
 */

import Link from "next/link";
import { usePathname } from "next/navigation";

import { ContextSwitcher } from "./context-switcher";

const NAV_ITEMS = [
  { label: "Ledger", href: "/ledger" },
  { label: "Accounts", href: "/accounts" },
  { label: "Reconciliation", href: "/reconciliation" },
  { label: "Documents", href: "/documents" },
  { label: "Messages", href: "/messages" },
] as const;

/** Whether `href` is the active route for the current `pathname`. */
function isActive(pathname: string | null, href: string): boolean {
  if (pathname === null) {
    return false;
  }
  return pathname === href || pathname.startsWith(`${href}/`);
}

export function Sidebar(): React.JSX.Element {
  const pathname = usePathname();

  return (
    <aside className="fixed left-0 top-0 z-20 flex h-screen w-60 flex-col border-r border-border bg-surface">
      <div className="flex h-16 items-center border-b border-border px-6">
        <span className="text-sm font-semibold tracking-tight text-ink">
          Unified FinOps
        </span>
      </div>

      {/* Context_Switcher mounted top-left of the sidebar (Req 5.1). */}
      <ContextSwitcher />

      <nav className="flex flex-1 flex-col gap-1 p-3">
        {NAV_ITEMS.map((item) => {
          const active = isActive(pathname, item.href);
          return (
            <Link
              key={item.href}
              href={item.href}
              aria-current={active ? "page" : undefined}
              className={`rounded-md px-3 py-2 text-sm transition-colors ${
                active
                  ? "bg-bg font-medium text-accent"
                  : "text-muted hover:bg-bg hover:text-ink"
              }`}
            >
              {item.label}
            </Link>
          );
        })}
      </nav>
    </aside>
  );
}
