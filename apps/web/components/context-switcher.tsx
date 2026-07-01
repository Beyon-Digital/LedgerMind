"use client";

/**
 * Context_Switcher — the dropdown at the top-left of the `Sidebar` that switches
 * the `Active_Tenant_Context` among the user's `Tenant_Mapping`s (Req 5.1, 5.2).
 *
 * It is populated with exactly one entry per `Tenant_Mapping` in the
 * `Auth_Session`. Selecting an entry calls
 * {@link useTenantContext}'s `setActiveTenant`, which sets the active tenant id,
 * resolves that mapping's scopes, and bumps the request epoch so all reads
 * re-scope to the selected context (Req 5.2, 5.4).
 *
 * Rendered as a native `<select>` so keyboard and screen-reader users get the
 * platform's accessible dropdown for free. When the session carries no mappings
 * there is nothing to switch between, so the control renders nothing.
 *
 * NOTE: this component is intentionally NOT yet mounted into the live
 * `Sidebar`/shell — task 16.1 wires the provider stack and mounts the switcher
 * top-left in the reused `Sidebar`.
 */

import { useAuthSession } from "../lib/auth/session";
import { useTenantContext } from "../lib/auth/tenant-context";

export function ContextSwitcher(): React.JSX.Element | null {
  const { session } = useAuthSession();
  const { activeTenantId, setActiveTenant } = useTenantContext();

  const mappings = session?.tenantMappings ?? [];
  if (mappings.length === 0) {
    return null;
  }

  return (
    <div className="px-3 py-3">
      <label htmlFor="context-switcher" className="sr-only">
        Active tenant context
      </label>
      <select
        id="context-switcher"
        aria-label="Active tenant context"
        value={activeTenantId}
        onChange={(event) => setActiveTenant(event.target.value)}
        className="w-full rounded-md border border-border bg-surface px-3 py-2 text-sm text-ink transition-colors hover:bg-bg focus:border-accent focus:outline-none focus:ring-1 focus:ring-accent"
      >
        {mappings.map((mapping) => (
          <option key={mapping.tenantId} value={mapping.tenantId}>
            {mapping.label}
          </option>
        ))}
      </select>
    </div>
  );
}
