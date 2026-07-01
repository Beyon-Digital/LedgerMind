import { render, renderHook, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import {
  AuthSessionProvider,
  decodeSession,
  useAuthSession,
  type TenantMapping,
} from "./session";

/**
 * Unit tests for the Auth_Session module.
 *
 * Covers `decodeSession` claim parsing (no signature verification — Req 5.1),
 * the `AuthSessionProvider` holding the token, and `useAuthSession` exposing
 * `{ session, isAuthenticated }`, including the unauthenticated state when no
 * token is held (Req 1.3).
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

const SAMPLE_CLAIMS = {
  sub: "user-1",
  active_tenant_context: "tenant-a",
  tenant_mappings: [
    { tenant_id: "tenant-a", schema_name: "schema_a", scopes: ["ledger:read", "ledger:write"] },
    { tenant_id: "tenant-b", schema_name: "schema_b", scopes: ["ledger:read"] },
  ],
};

describe("decodeSession", () => {
  it("parses tenant_mappings and active_tenant_context from the token claims", () => {
    const token = makeJwt(SAMPLE_CLAIMS);

    const session = decodeSession(token);

    expect(session.token).toBe(token);
    expect(session.activeTenantContext).toBe("tenant-a");
    expect(session.tenantMappings).toEqual<TenantMapping[]>([
      { tenantId: "tenant-a", label: "schema_a", scopes: ["ledger:read", "ledger:write"] },
      { tenantId: "tenant-b", label: "schema_b", scopes: ["ledger:read"] },
    ]);
  });

  it("derives the label from an explicit label claim when present", () => {
    const token = makeJwt({
      active_tenant_context: "tenant-a",
      tenant_mappings: [
        { tenant_id: "tenant-a", label: "Acme Corp", schema_name: "schema_a", scopes: [] },
      ],
    });

    expect(decodeSession(token).tenantMappings[0]?.label).toBe("Acme Corp");
  });

  it("falls back to the tenant id for the label when no label or schema_name exists", () => {
    const token = makeJwt({
      active_tenant_context: "tenant-a",
      tenant_mappings: [{ tenant_id: "tenant-a", scopes: [] }],
    });

    expect(decodeSession(token).tenantMappings[0]?.label).toBe("tenant-a");
  });

  it("drops mapping entries that lack a usable tenant_id and non-string scopes", () => {
    const token = makeJwt({
      active_tenant_context: "tenant-a",
      tenant_mappings: [
        { tenant_id: "tenant-a", scopes: ["ledger:read", 42, null, "invoice:approve"] },
        { schema_name: "orphan", scopes: ["x"] },
        "not-an-object",
      ],
    });

    const session = decodeSession(token);

    expect(session.tenantMappings).toHaveLength(1);
    expect(session.tenantMappings[0]?.scopes).toEqual(["ledger:read", "invoice:approve"]);
  });

  it("yields an empty mapping list and empty active context when claims are absent", () => {
    const token = makeJwt({ sub: "user-1" });

    const session = decodeSession(token);

    expect(session.tenantMappings).toEqual([]);
    expect(session.activeTenantContext).toBe("");
  });

  it("does not verify the signature (an arbitrary signature segment decodes fine)", () => {
    const header = base64Url(JSON.stringify({ alg: "none" }));
    const payload = base64Url(JSON.stringify(SAMPLE_CLAIMS));
    const token = `${header}.${payload}.totally-bogus-signature`;

    expect(() => decodeSession(token)).not.toThrow();
    expect(decodeSession(token).activeTenantContext).toBe("tenant-a");
  });

  it("throws on a structurally malformed token (no payload segment)", () => {
    expect(() => decodeSession("only-one-segment")).toThrow();
  });

  it("throws when the payload segment is not valid JSON", () => {
    const header = base64Url(JSON.stringify({ alg: "HS256" }));
    const payload = base64Url("this is not json");
    expect(() => decodeSession(`${header}.${payload}.sig`)).toThrow();
  });
});

describe("AuthSessionProvider + useAuthSession", () => {
  it("exposes the decoded session and an authenticated state when a token is held", () => {
    const token = makeJwt(SAMPLE_CLAIMS);

    const { result } = renderHook(() => useAuthSession(), {
      wrapper: ({ children }) => (
        <AuthSessionProvider token={token}>{children}</AuthSessionProvider>
      ),
    });

    expect(result.current.isAuthenticated).toBe(true);
    expect(result.current.session?.token).toBe(token);
    expect(result.current.session?.activeTenantContext).toBe("tenant-a");
    expect(result.current.session?.tenantMappings).toHaveLength(2);
  });

  it("surfaces the unauthenticated state when no token is held", () => {
    const { result } = renderHook(() => useAuthSession(), {
      wrapper: ({ children }) => (
        <AuthSessionProvider token={null}>{children}</AuthSessionProvider>
      ),
    });

    expect(result.current.isAuthenticated).toBe(false);
    expect(result.current.session).toBeNull();
  });

  it("surfaces the unauthenticated state when the held token cannot be decoded", () => {
    const { result } = renderHook(() => useAuthSession(), {
      wrapper: ({ children }) => (
        <AuthSessionProvider token="garbage-token">{children}</AuthSessionProvider>
      ),
    });

    expect(result.current.isAuthenticated).toBe(false);
    expect(result.current.session).toBeNull();
  });

  it("defaults to the unauthenticated state with no provider", () => {
    const { result } = renderHook(() => useAuthSession());

    expect(result.current.isAuthenticated).toBe(false);
    expect(result.current.session).toBeNull();
  });

  it("provides the session value to rendered descendants", () => {
    function Consumer(): React.JSX.Element {
      const { session, isAuthenticated } = useAuthSession();
      return (
        <div data-testid="state">
          {isAuthenticated ? session?.activeTenantContext : "unauthenticated"}
        </div>
      );
    }

    render(
      <AuthSessionProvider token={makeJwt(SAMPLE_CLAIMS)}>
        <Consumer />
      </AuthSessionProvider>,
    );

    expect(screen.getByTestId("state")).toHaveTextContent("tenant-a");
  });
});
