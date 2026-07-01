"use client";

/**
 * Scope_Gated_Action — the wrapper that mirrors server-side authorization in the
 * UI. It renders its children **enabled iff** the required `Operation_Scope` is
 * present in the `Active_Tenant_Context`'s scope set, and disabled or hidden
 * otherwise (Requirements 14.1, 14.2).
 *
 * The active scope set is read from {@link useTenantContext}, so the wrapper
 * re-evaluates automatically whenever the context (and therefore its scopes)
 * changes — a `Context_Switcher` selection bumps the context and React
 * re-renders this component with the new scopes (Requirement 14.3).
 *
 * This is a **usability mirror only**: it never authorizes anything. The API
 * still independently enforces RBAC/BOLA, so any gated operation that is
 * nonetheless attempted must handle an `Authorization_Error` returned by the
 * API (Requirement 14.4). Concretely, the disabled state is a UX affordance —
 * not a security control.
 *
 * Two presentation modes are supported:
 * - `"disable"` (default): keep the action visible but inert. The control stays
 *   discoverable (better for affordance/learnability and avoids surprising
 *   layout shifts) while being non-interactive. Implemented with a native
 *   `<fieldset disabled>` so descendant form controls are genuinely disabled
 *   for both pointer and keyboard, reinforced with `aria-disabled` and
 *   `pointer-events-none` so non-form children are inert too.
 * - `"hide"`: render nothing at all when the scope is absent.
 *
 * `"disable"` is the default because it preserves discoverability of the action
 * and keeps the surrounding layout stable; callers that must not even hint at a
 * forbidden action opt into `"hide"`.
 */

import { useTenantContext } from "../lib/auth/tenant-context";
import { scopeAllows } from "../lib/scopes/gate";

/** How a denied `Scope_Gated_Action` presents: inert-but-visible, or removed. */
export type ScopeGateMode = "disable" | "hide";

export interface ScopeGatedActionProps {
  /** The `Operation_Scope` the wrapped action requires (e.g. `"ledger:write"`). */
  required: string;
  /**
   * Presentation when the scope is absent. Defaults to `"disable"` (keep the
   * action visible but non-interactive) rather than `"hide"`.
   */
  mode?: ScopeGateMode;
  /** The action control(s) being gated. */
  children: React.ReactNode;
}

/**
 * Gate `children` on the presence of `required` in the active scope set.
 *
 * Returns the children enabled when allowed; when denied, returns either an
 * inert wrapper (`mode="disable"`) or `null` (`mode="hide"`). The rendered
 * wrapper carries `data-scope-gated`, `data-required-scope`, and `data-allowed`
 * attributes so the enabled/disabled outcome is observable in tests.
 */
export function ScopeGatedAction({
  required,
  mode = "disable",
  children,
}: ScopeGatedActionProps): React.JSX.Element | null {
  const { activeScopes } = useTenantContext();
  const allowed = scopeAllows(activeScopes, required);

  if (allowed) {
    // Enabled: render children unchanged. `display: contents` keeps the wrapper
    // out of the layout so gating is visually transparent when permitted.
    return (
      <div
        data-scope-gated=""
        data-required-scope={required}
        data-allowed="true"
        style={{ display: "contents" }}
      >
        {children}
      </div>
    );
  }

  if (mode === "hide") {
    return null;
  }

  // Disabled: native `<fieldset disabled>` disables descendant form controls for
  // pointer and keyboard; `pointer-events-none` + `aria-disabled` cover any
  // non-form clickable children. This is a usability mirror, not a guard.
  return (
    <fieldset
      disabled
      aria-disabled="true"
      data-scope-gated=""
      data-required-scope={required}
      data-allowed="false"
      className="m-0 min-w-0 border-0 p-0 opacity-50 pointer-events-none"
    >
      {children}
    </fieldset>
  );
}
