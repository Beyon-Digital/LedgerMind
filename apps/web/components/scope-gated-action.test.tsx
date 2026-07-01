import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { AuthSessionProvider } from "../lib/auth/session";
import { TenantContextProvider } from "../lib/auth/tenant-context";
import { ContextSwitcher } from "./context-switcher";
import { ScopeGatedAction } from "./scope-gated-action";
import { scopeAllows } from "../lib/scopes/gate";

/**
 * Unit tests for the scope gate.
 *
 * Covers the pure `scopeAllows` membership predicate (Req 14.1, 14.2) and the
 * `ScopeGatedAction` wrapper: enabled when the scope is present, disabled/hidden
 * when absent (Req 14.1, 14.2), and re-evaluation when the active context's
 * scope set changes via the Context_Switcher (Req 14.3). The wrapper is a
 * usability mirror only (Req 14.4); these tests assert the UI affordance, not an
 * authorization guarantee.
 */

/** Encode a string as URL-safe base64 (no padding), mirroring JWT segments. */
function base64Url(input: string): string {
  const base64 = Buffer.from(input, "utf-8").toString("base64");
  return base64.replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

/** Build an unsigned-looking JWT (`header.payload.signature`) for some claims. */
function makeJwt(claims: Record<string, unknown>): string {
  const header = base64Url(JSON.stringify({ alg: "HS256", typ: "JWT" }));
  const payload = base64Url(JSON.stringify(claims));
  return `${header}.${payload}.signature-not-verified`;
}

/** tenant-a has ledger:write; tenant-b does not. */
const TOKEN = makeJwt({
  active_tenant_context: "tenant-a",
  tenant_mappings: [
    { tenant_id: "tenant-a", label: "Acme", scopes: ["ledger:read", "ledger:write"] },
    { tenant_id: "tenant-b", label: "Globex", scopes: ["ledger:read"] },
  ],
});

function renderWithToken(token: string | null, ui: React.ReactNode) {
  return render(
    <AuthSessionProvider token={token}>
      <TenantContextProvider>{ui}</TenantContextProvider>
    </AuthSessionProvider>,
  );
}

describe("scopeAllows", () => {
  it("returns true iff the required scope is present", () => {
    expect(scopeAllows(["ledger:read", "ledger:write"], "ledger:write")).toBe(true);
    expect(scopeAllows(["ledger:read"], "ledger:write")).toBe(false);
  });

  it("returns false for an empty scope set", () => {
    expect(scopeAllows([], "ledger:write")).toBe(false);
  });

  it("matches scopes exactly and case-sensitively", () => {
    expect(scopeAllows(["Ledger:Write"], "ledger:write")).toBe(false);
    expect(scopeAllows(["ledger:write:extra"], "ledger:write")).toBe(false);
  });
});

describe("ScopeGatedAction", () => {
  it("renders the action enabled when the active scopes include the required scope", () => {
    renderWithToken(
      TOKEN,
      <ScopeGatedAction required="ledger:write">
        <button type="button">Book entry</button>
      </ScopeGatedAction>,
    );

    expect(screen.getByRole("button", { name: "Book entry" })).toBeEnabled();
    expect(screen.queryByRole("group")).toBeNull(); // no disabling fieldset
  });

  it("renders the action disabled when the required scope is absent (default mode)", () => {
    // Token's initial context is tenant-a; render against tenant-b's scopes by
    // gating on a scope tenant-a also lacks.
    renderWithToken(
      TOKEN,
      <ScopeGatedAction required="invoice:approve">
        <button type="button">Override reconciliation</button>
      </ScopeGatedAction>,
    );

    expect(
      screen.getByRole("button", { name: "Override reconciliation" }),
    ).toBeDisabled();
    const fieldset = screen.getByRole("group");
    expect(fieldset).toHaveAttribute("data-allowed", "false");
    expect(fieldset).toHaveAttribute("aria-disabled", "true");
  });

  it("renders nothing when the scope is absent and mode is hide", () => {
    renderWithToken(
      TOKEN,
      <ScopeGatedAction required="invoice:approve" mode="hide">
        <button type="button">Override reconciliation</button>
      </ScopeGatedAction>,
    );

    expect(
      screen.queryByRole("button", { name: "Override reconciliation" }),
    ).toBeNull();
  });

  it("re-evaluates when the active context's scope set changes", () => {
    renderWithToken(
      TOKEN,
      <>
        <ContextSwitcher />
        <ScopeGatedAction required="ledger:write">
          <button type="button">Book entry</button>
        </ScopeGatedAction>
      </>,
    );

    // tenant-a has ledger:write → enabled.
    expect(screen.getByRole("button", { name: "Book entry" })).toBeEnabled();

    // Switch to tenant-b, which lacks ledger:write → becomes disabled.
    fireEvent.change(screen.getByLabelText("Active tenant context"), {
      target: { value: "tenant-b" },
    });

    expect(screen.getByRole("button", { name: "Book entry" })).toBeDisabled();
  });
});
