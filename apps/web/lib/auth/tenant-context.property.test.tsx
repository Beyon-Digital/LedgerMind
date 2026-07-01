import { act, cleanup, render } from "@testing-library/react";
import fc from "fast-check";
import { describe, it } from "vitest";

import { AuthSessionProvider } from "./session";
import {
  TenantContextProvider,
  useTenantContext,
  type TenantContextValue,
} from "./tenant-context";

/**
 * Property-based test for Property 8 of the web-application spec.
 *
 * # Feature: web-application, Property 8: A context switch re-scopes tenant and actions
 *
 * *For any* selected `Tenant_Mapping`, after the switch the `Active_Tenant_Context`
 * equals that mapping's tenant id, `activeScopes` equals its scopes, the request
 * epoch advances, and every scope-gated action re-evaluates against the new
 * mapping's scopes.
 *
 * **Validates: Requirements 5.2, 5.4, 5.5, 14.3**
 *
 * The `Scope_Gated_Action` wrapper itself is implemented later (task 8.1), so a
 * minimal scope-gated probe is modelled inline here: a control that is enabled
 * iff a required `Operation_Scope` is present in the live `activeScopes`. Its
 * post-switch enabled state proves the re-evaluation required by Req 14.3 / 5.4.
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

/** The pool of `Operation_Scope`s mappings may grant and actions may require. */
const SCOPE_POOL = [
  "ledger:read",
  "ledger:write",
  "invoice:approve",
  "report:view",
  "admin:all",
] as const;

interface GeneratedMapping {
  tenant_id: string;
  label: string;
  scopes: string[];
}

/**
 * Generate a session shape with ≥2 distinct mappings, an active context naming
 * one of them, a switch target naming a different one, and a required scope for
 * the modelled scope-gated action.
 */
const scenarioArb = fc
  .uniqueArray(fc.string({ minLength: 1, maxLength: 8 }), {
    minLength: 2,
    maxLength: 5,
  })
  .chain((tenantIds) =>
    fc.record({
      mappings: fc.tuple(
        ...tenantIds.map((tenantId) =>
          fc.record({
            tenant_id: fc.constant(tenantId),
            label: fc.constant(tenantId),
            scopes: fc.subarray([...SCOPE_POOL]),
          }),
        ),
      ),
      activeIndex: fc.integer({ min: 0, max: tenantIds.length - 1 }),
      // Offset 1..n-1 added to the active index (mod n) guarantees a target
      // distinct from the active tenant, so the epoch is expected to advance.
      targetOffset: fc.integer({ min: 1, max: tenantIds.length - 1 }),
      requiredScope: fc.constantFrom(...SCOPE_POOL),
    }),
  );

describe("Property 8: A context switch re-scopes tenant and actions", () => {
  it("# Feature: web-application, Property 8: A context switch re-scopes tenant and actions", () => {
    fc.assert(
      fc.property(scenarioArb, (scenario) => {
        const mappings = scenario.mappings as GeneratedMapping[];
        const activeTenant = mappings[scenario.activeIndex]!.tenant_id;
        const targetIndex =
          (scenario.activeIndex + scenario.targetOffset) % mappings.length;
        const target = mappings[targetIndex]!;

        const token = makeJwt({
          active_tenant_context: activeTenant,
          tenant_mappings: mappings,
        });

        // Capture the live context value and model a scope-gated action whose
        // enabled state derives from the live scope set (re-evaluates on change).
        let api: TenantContextValue | null = null;

        function Capture(): null {
          api = useTenantContext();
          return null;
        }

        function GatedAction(): React.JSX.Element {
          const { activeScopes } = useTenantContext();
          const allowed = activeScopes.includes(scenario.requiredScope);
          return (
            <button type="button" disabled={!allowed} data-testid="gated">
              act
            </button>
          );
        }

        const { getByTestId, unmount } = render(
          <AuthSessionProvider token={token}>
            <TenantContextProvider>
              <Capture />
              <GatedAction />
            </TenantContextProvider>
          </AuthSessionProvider>,
        );

        try {
          if (api === null) {
            throw new Error("context value was not captured");
          }
          const initialEpoch = (api as TenantContextValue).epoch;

          act(() => {
            (api as TenantContextValue).setActiveTenant(target.tenant_id);
          });

          const current = api as TenantContextValue;

          // Req 5.2 / 5.5: the active tenant id is the selected mapping's id.
          if (current.activeTenantId !== target.tenant_id) {
            return false;
          }

          // Req 5.4 / 14.3: scopes are re-scoped to the selected mapping's scopes.
          if (
            current.activeScopes.length !== target.scopes.length ||
            !current.activeScopes.every(
              (scope, index) => scope === target.scopes[index]!,
            )
          ) {
            return false;
          }

          // The epoch advances on the switch (re-scopes every read).
          if (current.epoch !== initialEpoch + 1) {
            return false;
          }

          // Req 14.3: the scope-gated action re-evaluated against new scopes.
          const gated = getByTestId("gated") as HTMLButtonElement;
          const expectedAllowed = target.scopes.includes(scenario.requiredScope);
          if (gated.disabled === expectedAllowed) {
            return false;
          }

          return true;
        } finally {
          unmount();
          cleanup();
        }
      }),
      { numRuns: 100 },
    );
  });
});
