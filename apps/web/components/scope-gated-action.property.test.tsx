import { cleanup, render, within } from "@testing-library/react";
import fc from "fast-check";
import { describe, it } from "vitest";

import { AuthSessionProvider } from "../lib/auth/session";
import { TenantContextProvider } from "../lib/auth/tenant-context";
import { scopeAllows } from "../lib/scopes/gate";
import { ScopeGatedAction } from "./scope-gated-action";

/**
 * Property-based test for Property 9 of the web-application spec.
 *
 * # Feature: web-application, Property 9: Scope-gated actions are enabled iff the scope is present
 *
 * *For any* `Active_Tenant_Context` scope set and any action with a required
 * `Operation_Scope`, the `Scope_Gated_Action` renders the action enabled iff the
 * required scope is present in the set, and disabled (`mode="disable"`) or hidden
 * (`mode="hide"`) otherwise.
 *
 * **Validates: Requirements 8.7, 9.6, 14.1, 14.2**
 *
 * The active scope set is driven end-to-end through the real providers: a JWT
 * whose active `Tenant_Mapping` carries the generated scope set is fed to
 * `AuthSessionProvider` + `TenantContextProvider`, so the wrapper reads the
 * scopes exactly as it does in production. This is a usability mirror only
 * (Req 14.4); the assertion is about the UI affordance, not authorization.
 */

/** Encode a string as URL-safe base64 (no padding), mirroring JWT segments. */
function base64Url(input: string): string {
  const base64 = Buffer.from(input, "utf-8").toString("base64");
  return base64.replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

/** Build an unsigned-looking JWT (`header.payload.signature`) for a claims object. */
function makeJwt(claims: Record<string, unknown>): string {
  const header = base64Url(JSON.stringify({ alg: "HS256", typ: "JWT" }));
  const payload = base64Url(JSON.stringify(claims));
  return `${header}.${payload}.signature-not-verified`;
}

/** A realistic pool of opaque `Operation_Scope` permission strings. */
const SCOPE_POOL = [
  "ledger:read",
  "ledger:write",
  "invoice:approve",
  "report:view",
  "reconciliation:override",
  "admin:all",
] as const;

/**
 * Generate an active scope set (any subset of the pool, including empty) plus a
 * required scope. Drawing the required scope from the same pool means roughly
 * half of the generated cases have the scope present and half absent, so both
 * sides of the "iff" are exercised. An extra out-of-pool required scope keeps
 * the always-absent case represented as well.
 */
const scenarioArb = fc.record({
  scopes: fc.subarray([...SCOPE_POOL]),
  required: fc.oneof(
    fc.constantFrom(...SCOPE_POOL),
    fc.constant("never:granted"),
    // Free-form scope strings: opaque, exact-match permission tokens.
    fc.string({ unit: "grapheme", minLength: 1, maxLength: 12 }),
  ),
});

/**
 * Whether a control is effectively disabled in the DOM: either its own
 * `disabled` property is set, or it sits inside a disabled `<fieldset>`. jsdom
 * does not propagate a disabled fieldset to a descendant button's `.disabled`
 * property, so the ancestor check mirrors real browser semantics (and the
 * `ScopeGatedAction` disables via `<fieldset disabled>`).
 */
function isEffectivelyDisabled(button: HTMLButtonElement): boolean {
  if (button.disabled) {
    return true;
  }
  const fieldset = button.closest("fieldset");
  return fieldset !== null && fieldset.hasAttribute("disabled");
}

function renderGated(
  scopes: readonly string[],
  required: string,
  mode: "disable" | "hide",
) {
  const token = makeJwt({
    active_tenant_context: "tenant-a",
    tenant_mappings: [
      { tenant_id: "tenant-a", label: "Acme", scopes: [...scopes] },
    ],
  });

  return render(
    <AuthSessionProvider token={token}>
      <TenantContextProvider>
        <ScopeGatedAction required={required} mode={mode}>
          <button type="button">Gated action</button>
        </ScopeGatedAction>
      </TenantContextProvider>
    </AuthSessionProvider>,
  );
}

describe("Property 9: Scope-gated actions are enabled iff the scope is present", () => {
  it("# Feature: web-application, Property 9: Scope-gated actions are enabled iff the scope is present", () => {
    fc.assert(
      fc.property(scenarioArb, ({ scopes, required }) => {
        const expectedAllowed = scopeAllows(scopes, required);

        // --- mode="disable": control stays visible, enabled iff allowed ------
        {
          const { container, getByRole, unmount } = renderGated(
            scopes,
            required,
            "disable",
          );
          try {
            const button = getByRole("button", {
              name: "Gated action",
            }) as HTMLButtonElement;
            // Enabled iff the scope is present.
            if (isEffectivelyDisabled(button) === expectedAllowed) {
              return false;
            }
            // The wrapper reports the same allowed outcome via its data attrs.
            const wrapper = container.querySelector<HTMLElement>(
              "[data-scope-gated]",
            );
            if (wrapper === null) {
              return false;
            }
            if (
              wrapper.getAttribute("data-allowed") !== String(expectedAllowed)
            ) {
              return false;
            }
            if (wrapper.getAttribute("data-required-scope") !== required) {
              return false;
            }
          } finally {
            unmount();
          }
        }

        // --- mode="hide": control is present iff allowed --------------------
        {
          const { container, unmount } = renderGated(scopes, required, "hide");
          try {
            const scope = within(container);
            const button = scope.queryByRole("button", {
              name: "Gated action",
            });
            const present = button !== null;
            // Present iff the scope is present; when present it must be enabled.
            if (present !== expectedAllowed) {
              return false;
            }
            if (present && isEffectivelyDisabled(button as HTMLButtonElement)) {
              return false;
            }
          } finally {
            unmount();
          }
        }

        return true;
      }),
      { numRuns: 100 },
    );

    cleanup();
  });
});
