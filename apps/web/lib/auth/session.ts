"use client";

/**
 * Auth_Session — holds the current bearer JWT and exposes its decoded
 * `tenant_mappings` and `active_tenant_context` claims to the rest of the
 * dashboard (Requirements 1.3, 5.1).
 *
 * Scope and non-goals:
 * - Building, refreshing, or signing the token is out of scope: the Web_App is
 *   assumed to obtain a signed JWT from an external mechanism. This module only
 *   *holds* the token, *decodes* its claims, and *surfaces* an unauthenticated
 *   state when no token is held.
 * - {@link decodeSession} performs NO signature verification — that is the
 *   server's job (`apps/core` `auth::resolve_tenant_context`). The client merely reads the claims
 *   it needs to populate the Context_Switcher and attach identity to requests.
 *
 * The decoded {@link AuthSession} feeds the `GraphQL_Client` and
 * `Realtime_Client` (the bearer) and the `Active_Tenant_Context` provider (the
 * initial `tenant_mappings`/`active_tenant_context`).
 */

import { createContext, createElement, useContext, useMemo, type ReactNode } from "react";

/**
 * One entry from the JWT's `tenant_mappings`, pairing a tenant identifier with
 * its granted RBAC scopes. `label` is the human-readable name shown in the
 * Context_Switcher.
 */
export interface TenantMapping {
  tenantId: string;
  label: string;
  scopes: string[];
}

/**
 * The decoded session: the raw bearer token plus the tenant mappings and the
 * initial active tenant context read from the token's claims.
 */
export interface AuthSession {
  token: string;
  tenantMappings: TenantMapping[];
  /** Initial active tenant identifier taken from the JWT's `active_tenant_context`. */
  activeTenantContext: string;
}

/**
 * Decode the URL-safe base64 payload segment of a JWT into a UTF-8 string.
 *
 * JWTs are `header.payload.signature`, each segment base64url-encoded. We never
 * verify the signature here (the server owns that); we only read the payload.
 *
 * @throws Error if the segment is not valid base64url.
 */
function base64UrlDecode(segment: string): string {
  let base64 = segment.replace(/-/g, "+").replace(/_/g, "/");
  const remainder = base64.length % 4;
  if (remainder === 2) {
    base64 += "==";
  } else if (remainder === 3) {
    base64 += "=";
  } else if (remainder === 1) {
    throw new Error("Invalid base64url segment");
  }

  let binary: string;
  if (typeof atob === "function") {
    binary = atob(base64);
  } else {
    // Node/SSR fallback when the global `atob` is unavailable.
    binary = Buffer.from(base64, "base64").toString("binary");
  }

  const bytes = Uint8Array.from(binary, (char) => char.charCodeAt(0));
  return new TextDecoder().decode(bytes);
}

/**
 * Map a raw `tenant_mappings` claim entry onto a {@link TenantMapping}.
 *
 * The server's claim shape (see `apps/core/src/auth.rs`) is
 * `{ tenant_id, schema_name, scopes }`. There is no dedicated `label` claim, so
 * a display label is derived: an explicit `label` if the issuer supplies one,
 * otherwise the `schema_name`, otherwise the `tenant_id` itself. Entries
 * lacking a usable `tenant_id` are dropped by {@link decodeSession}.
 */
function toTenantMapping(entry: Record<string, unknown>): TenantMapping | null {
  const tenantId = entry.tenant_id;
  if (typeof tenantId !== "string" || tenantId.length === 0) {
    return null;
  }

  const rawScopes = entry.scopes;
  const scopes = Array.isArray(rawScopes)
    ? rawScopes.filter((scope): scope is string => typeof scope === "string")
    : [];

  const label =
    typeof entry.label === "string" && entry.label.length > 0
      ? entry.label
      : typeof entry.schema_name === "string" && entry.schema_name.length > 0
        ? entry.schema_name
        : tenantId;

  return { tenantId, label, scopes };
}

/**
 * Decode a bearer JWT into an {@link AuthSession} by reading its
 * `tenant_mappings` and `active_tenant_context` claims. No signature
 * verification is performed (Requirement 5.1).
 *
 * @param token The raw bearer JWT string.
 * @returns The decoded session, carrying the verbatim token, the parsed tenant
 *   mappings, and the initial active tenant context.
 * @throws Error if the token is structurally malformed or its payload is not
 *   valid JSON. Callers that need a non-throwing path (for example the
 *   {@link AuthSessionProvider}) should catch and treat the failure as an
 *   unauthenticated state.
 */
export function decodeSession(token: string): AuthSession {
  const payloadSegment = token.split(".")[1];
  if (payloadSegment === undefined || payloadSegment.length === 0) {
    throw new Error("Malformed JWT: missing payload segment");
  }

  let claims: unknown;
  try {
    claims = JSON.parse(base64UrlDecode(payloadSegment));
  } catch (cause) {
    throw new Error("Malformed JWT: payload is not valid JSON", {
      cause: cause as Error,
    });
  }

  if (typeof claims !== "object" || claims === null) {
    throw new Error("Malformed JWT: payload is not an object");
  }

  const payload = claims as Record<string, unknown>;

  const rawMappings = Array.isArray(payload.tenant_mappings) ? payload.tenant_mappings : [];
  const tenantMappings = rawMappings
    .filter(
      (entry): entry is Record<string, unknown> => typeof entry === "object" && entry !== null,
    )
    .map(toTenantMapping)
    .filter((mapping): mapping is TenantMapping => mapping !== null);

  const activeTenantContext =
    typeof payload.active_tenant_context === "string" ? payload.active_tenant_context : "";

  return { token, tenantMappings, activeTenantContext };
}

/** The value exposed by {@link useAuthSession}. */
export interface AuthSessionValue {
  session: AuthSession | null;
  isAuthenticated: boolean;
}

const UNAUTHENTICATED: AuthSessionValue = {
  session: null,
  isAuthenticated: false,
};

const AuthSessionContext = createContext<AuthSessionValue>(UNAUTHENTICATED);

/**
 * Holds the current bearer token and exposes its decoded {@link AuthSession} to
 * descendants.
 *
 * - When `token` is `null`, or the token cannot be decoded, the provider
 *   surfaces an unauthenticated state (`session = null`,
 *   `isAuthenticated = false`) that drives the app's re-authentication prompt
 *   (Requirement 1.3).
 * - Decoding is memoized on the token so a re-render with an unchanged token
 *   does not re-parse the JWT, and superseding the token yields a fresh
 *   session (Requirement 1.7).
 */
export function AuthSessionProvider({
  token,
  tenantMappingsOverride,
  activeTenantContextOverride,
  children,
}: {
  token: string | null;
  tenantMappingsOverride?: TenantMapping[];
  activeTenantContextOverride?: string;
  children: ReactNode;
}): React.JSX.Element {
  const value = useMemo<AuthSessionValue>(() => {
    if (token === null || token.length === 0) {
      return UNAUTHENTICATED;
    }

    try {
      const decoded = decodeSession(token);
      return {
        session: {
          ...decoded,
          tenantMappings: tenantMappingsOverride ?? decoded.tenantMappings,
          activeTenantContext: activeTenantContextOverride ?? decoded.activeTenantContext,
        },
        isAuthenticated: true,
      };
    } catch {
      // A malformed/undecodable token is treated as no session at all rather
      // than crashing the provider — the app shows the unauthenticated state.
      return UNAUTHENTICATED;
    }
  }, [activeTenantContextOverride, tenantMappingsOverride, token]);

  return createElement(AuthSessionContext.Provider, { value }, children);
}

/**
 * Read the current {@link AuthSession} and whether a session is held.
 *
 * Consumers use `session.token` as the bearer for the `GraphQL_Client` and
 * `Realtime_Client`, and `isAuthenticated` to decide between the authenticated
 * UI and the re-authentication prompt (Requirements 1.1, 1.3, 12.1).
 */
export function useAuthSession(): AuthSessionValue {
  return useContext(AuthSessionContext);
}
