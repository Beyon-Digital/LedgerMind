import { DashboardLayout } from "@/components/dashboard-layout";

import { DashboardProviders } from "./providers";

/**
 * Route-group layout for all authenticated dashboard pages.
 *
 * Wrapping the `(dashboard)` segment (rather than the root layout) keeps the
 * shell scoped to dashboard routes — e.g. `app/(dashboard)/ledger` — so
 * non-dashboard routes (such as the marketing landing page) are not framed by
 * the Sidebar/TopNav chrome or the authenticated provider stack.
 *
 * The full provider stack (AuthSession → TenantContext → GraphQL → Overlay →
 * CommandPalette) is composed by {@link DashboardProviders} and wraps the reused
 * {@link DashboardLayout}. That ordering puts the session/tenant/GraphQL layers
 * above the shell so the `Context_Switcher` in the `Sidebar` can read the session
 * and switch tenants, and puts the overlays/palette above every view so they are
 * reachable everywhere (Requirement 6.6). Children render inside the
 * DashboardLayout main content region.
 */
export default function DashboardGroupLayout({
  children,
}: {
  children: React.ReactNode;
}): React.JSX.Element {
  return (
    <DashboardProviders>
      <DashboardLayout>{children}</DashboardLayout>
    </DashboardProviders>
  );
}
