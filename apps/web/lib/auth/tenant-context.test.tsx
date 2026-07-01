import { act, fireEvent, render, renderHook, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { AuthSessionProvider } from "./session";
import { TenantContextProvider, useTenantContext } from "./tenant-context";
import { ContextSwitcher } from "../../components/context-switcher";

/**
 * Unit tests for the Active_Tenant_Context provider and the Context_Switcher.
 *
 * Covers initial active tenant + scope resolution from the JWT (Req 5.1), the
 * context-switch re-scoping (set active tenant, resolve its scopes, bump the
 * epoch — Req 5.2, 5.4), session-supersession epoch bumps (Req 1.7), and the
 * Context_Switcher rendering one entry per Tenant_Mapping (Req 5.1).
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

const TOKEN_A = makeJwt({
  active_tenant_context: "tenant-a",
  tenant_mappings: [
    { tenant_id: "tenant-a", label: "Acme", scopes: ["ledger:read", "ledger:write"] },
    { tenant_id: "tenant-b", label: "Globex", scopes: ["ledger:read"] },
  ],
});

function wrapperFor(token: string | null) {
  return function Wrapper({ children }: { children: React.ReactNode }): React.JSX.Element {
    return (
      <AuthSessionProvider token={token}>
        <TenantContextProvider>{children}</TenantContextProvider>
      </AuthSessionProvider>
    );
  };
}

describe("TenantContextProvider + useTenantContext", () => {
  it("derives the initial active tenant and its scopes from the JWT", () => {
    const { result } = renderHook(() => useTenantContext(), {
      wrapper: wrapperFor(TOKEN_A),
    });

    expect(result.current.activeTenantId).toBe("tenant-a");
    expect(result.current.activeScopes).toEqual(["ledger:read", "ledger:write"]);
    expect(result.current.epoch).toBe(0);
  });

  it("re-scopes the active tenant, its scopes, and bumps the epoch on a switch", () => {
    const { result } = renderHook(() => useTenantContext(), {
      wrapper: wrapperFor(TOKEN_A),
    });

    act(() => {
      result.current.setActiveTenant("tenant-b");
    });

    expect(result.current.activeTenantId).toBe("tenant-b");
    expect(result.current.activeScopes).toEqual(["ledger:read"]);
    expect(result.current.epoch).toBe(1);
  });

  it("ignores selecting the already-active tenant (no epoch bump)", () => {
    const { result } = renderHook(() => useTenantContext(), {
      wrapper: wrapperFor(TOKEN_A),
    });

    act(() => {
      result.current.setActiveTenant("tenant-a");
    });

    expect(result.current.activeTenantId).toBe("tenant-a");
    expect(result.current.epoch).toBe(0);
  });

  it("ignores an unknown tenant id (defensive no-op)", () => {
    const { result } = renderHook(() => useTenantContext(), {
      wrapper: wrapperFor(TOKEN_A),
    });

    act(() => {
      result.current.setActiveTenant("tenant-unknown");
    });

    expect(result.current.activeTenantId).toBe("tenant-a");
    expect(result.current.activeScopes).toEqual(["ledger:read", "ledger:write"]);
    expect(result.current.epoch).toBe(0);
  });

  it("falls back to the first mapping when active_tenant_context names no mapping", () => {
    const token = makeJwt({
      active_tenant_context: "tenant-missing",
      tenant_mappings: [{ tenant_id: "tenant-only", label: "Only", scopes: ["x"] }],
    });

    const { result } = renderHook(() => useTenantContext(), {
      wrapper: wrapperFor(token),
    });

    expect(result.current.activeTenantId).toBe("tenant-only");
    expect(result.current.activeScopes).toEqual(["x"]);
  });

  it("re-initializes and bumps the epoch when the session token is superseded", () => {
    let snapshot = { activeTenantId: "", activeScopes: [] as string[], epoch: -1 };

    function Probe(): React.JSX.Element {
      snapshot = useTenantContext();
      return <div />;
    }

    function Tree({ token }: { token: string }): React.JSX.Element {
      return (
        <AuthSessionProvider token={token}>
          <TenantContextProvider>
            <Probe />
          </TenantContextProvider>
        </AuthSessionProvider>
      );
    }

    const { rerender } = render(<Tree token={TOKEN_A} />);

    expect(snapshot.activeTenantId).toBe("tenant-a");
    expect(snapshot.epoch).toBe(0);

    const tokenC = makeJwt({
      active_tenant_context: "tenant-c",
      tenant_mappings: [{ tenant_id: "tenant-c", label: "Initech", scopes: ["invoice:approve"] }],
    });

    rerender(<Tree token={tokenC} />);

    expect(snapshot.activeTenantId).toBe("tenant-c");
    expect(snapshot.activeScopes).toEqual(["invoice:approve"]);
    expect(snapshot.epoch).toBe(1);
  });

  it("exposes a safe default outside any provider", () => {
    const { result } = renderHook(() => useTenantContext());

    expect(result.current.activeTenantId).toBe("");
    expect(result.current.activeScopes).toEqual([]);
    expect(result.current.epoch).toBe(0);
    expect(() => result.current.setActiveTenant("anything")).not.toThrow();
  });
});

describe("ContextSwitcher", () => {
  it("renders one option per Tenant_Mapping with the active tenant selected", () => {
    render(
      <AuthSessionProvider token={TOKEN_A}>
        <TenantContextProvider>
          <ContextSwitcher />
        </TenantContextProvider>
      </AuthSessionProvider>,
    );

    const select = screen.getByLabelText<HTMLSelectElement>("Active tenant context");
    const options = Array.from(select.querySelectorAll("option"));

    expect(options.map((option) => option.value)).toEqual(["tenant-a", "tenant-b"]);
    expect(options.map((option) => option.textContent)).toEqual(["Acme", "Globex"]);
    expect(select.value).toBe("tenant-a");
  });

  it("switches the active context when a different entry is selected", () => {
    function Probe(): React.JSX.Element {
      const { activeTenantId, epoch } = useTenantContext();
      return (
        <div data-testid="probe">{`${activeTenantId}:${epoch}`}</div>
      );
    }

    render(
      <AuthSessionProvider token={TOKEN_A}>
        <TenantContextProvider>
          <ContextSwitcher />
          <Probe />
        </TenantContextProvider>
      </AuthSessionProvider>,
    );

    expect(screen.getByTestId("probe")).toHaveTextContent("tenant-a:0");

    fireEvent.change(screen.getByLabelText("Active tenant context"), {
      target: { value: "tenant-b" },
    });

    expect(screen.getByTestId("probe")).toHaveTextContent("tenant-b:1");
  });

  it("renders nothing when the session carries no mappings", () => {
    const token = makeJwt({ active_tenant_context: "", tenant_mappings: [] });

    const { container } = render(
      <AuthSessionProvider token={token}>
        <TenantContextProvider>
          <ContextSwitcher />
        </TenantContextProvider>
      </AuthSessionProvider>,
    );

    expect(container.querySelector("select")).toBeNull();
  });
});
