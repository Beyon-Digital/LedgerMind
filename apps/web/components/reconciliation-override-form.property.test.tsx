import { cleanup, fireEvent, render } from "@testing-library/react";
import fc from "fast-check";
import { type Client, Provider as UrqlProvider } from "urql";
import { describe, it } from "vitest";

import ReconciliationOverrideForm from "./reconciliation-override-form";
import { OverlayProvider } from "./overlay-provider";
import { AuthSessionProvider } from "../lib/auth/session";
import { TenantContextProvider } from "../lib/auth/tenant-context";

/**
 * Property-based test for Property 11 of the web-application spec.
 *
 * # Feature: web-application, Property 11: The override submit gate equals reason-non-empty
 *
 * *For any* `overrideReason` value, the `Reconciliation_Override_Form` submit
 * control is enabled iff the reason is non-empty (once trimmed).
 *
 * **Validates: Requirements 9.2**
 *
 * The reason is typed into the real form (rendered through the same providers
 * used in production) and the submit control's effective disabled state is read
 * back from the DOM. The active `Tenant_Mapping` always carries `invoice:approve`
 * so the `Scope_Gated_Action` gate (Property 9 / Req 9.6) never confounds the
 * assertion — only the reason-non-empty gate can toggle the control here.
 */

/** Encode a string as URL-safe base64 (no padding), mirroring JWT segments. */
function base64Url(input: string): string {
  return Buffer.from(input, "utf-8")
    .toString("base64")
    .replace(/\+/g, "-")
    .replace(/\//g, "_")
    .replace(/=+$/, "");
}

/** A token whose active tenant carries `invoice:approve` (scope gate open). */
function makeToken(): string {
  const header = base64Url(JSON.stringify({ alg: "HS256", typ: "JWT" }));
  const payload = base64Url(
    JSON.stringify({
      active_tenant_context: "tenant-a",
      tenant_mappings: [
        { tenant_id: "tenant-a", label: "Acme", scopes: ["invoice:approve"] },
      ],
    }),
  );
  return `${header}.${payload}.signature-not-verified`;
}

/** A fake urql `Client`; the mutation is never invoked in this gate test. */
const client = {
  mutation: () => ({ toPromise: async () => ({ data: {} }) }),
} as unknown as Client;

/**
 * Whether the submit control is effectively disabled: either its own `disabled`
 * property is set, or it sits inside a disabled `<fieldset>` (the
 * `Scope_Gated_Action` disables via `<fieldset disabled>`, which jsdom does not
 * propagate to a descendant button's `.disabled`).
 */
function isEffectivelyDisabled(button: HTMLButtonElement): boolean {
  if (button.disabled) {
    return true;
  }
  const fieldset = button.closest("fieldset");
  return fieldset !== null && fieldset.hasAttribute("disabled");
}

describe("Property 11: The override submit gate equals reason-non-empty", () => {
  it("# Feature: web-application, Property 11: The override submit gate equals reason-non-empty", () => {
    fc.assert(
      fc.property(
        fc.oneof(
          // Arbitrary strings (may be empty or contain any characters).
          fc.string({ unit: "grapheme" }),
          // Whitespace-only strings, to exercise the trim boundary directly.
          fc.string({
            unit: fc.constantFrom(" ", "\t", "\n", "\r", "\f", "\v"),
            maxLength: 8,
          }),
        ),
        (overrideReason) => {
          const { getByRole, getByLabelText, unmount } = render(
            <UrqlProvider value={client}>
              <AuthSessionProvider token={makeToken()}>
                <TenantContextProvider>
                  <OverlayProvider>
                    <ReconciliationOverrideForm />
                  </OverlayProvider>
                </TenantContextProvider>
              </AuthSessionProvider>
            </UrqlProvider>,
          );
          try {
            fireEvent.change(getByLabelText("Override reason"), {
              target: { value: overrideReason },
            });

            const button = getByRole("button", {
              name: /Override reconciliation|Overriding/,
            }) as HTMLButtonElement;

            const enabled = !isEffectivelyDisabled(button);
            const reasonNonEmpty = overrideReason.trim() !== "";

            // The gate must equal reason-non-empty (Req 9.2).
            return enabled === reasonNonEmpty;
          } finally {
            unmount();
          }
        },
      ),
      { numRuns: 100 },
    );

    cleanup();
  });
});
