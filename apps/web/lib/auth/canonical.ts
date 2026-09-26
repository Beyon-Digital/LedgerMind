"use client";

import {
  BrowserAuthClient,
  browserGenerateCodeChallengeAsync,
  browserGenerateCodeVerifier,
} from "./oidc";

export const AUTH_TOKEN_STORAGE_KEY = "finops.authToken";
export const AUTH_REFRESH_TOKEN_STORAGE_KEY = "finops.authRefreshToken";
export const AUTH_PKCE_VERIFIER_STORAGE_KEY = "finops.auth.pkceVerifier";
export const AUTH_STATE_STORAGE_KEY = "finops.auth.state";

function configured(name: string): string | null {
  const value =
    name === "NEXT_PUBLIC_AUTH_ISSUER_URL"
      ? process.env.NEXT_PUBLIC_AUTH_ISSUER_URL
      : name === "NEXT_PUBLIC_AUTH_CLIENT_ID"
        ? process.env.NEXT_PUBLIC_AUTH_CLIENT_ID
        : process.env.NEXT_PUBLIC_AUTH_AUDIENCE;
  return typeof value === "string" && value.trim() !== "" ? value : null;
}

export function canonicalAuthIssuer(): string | null {
  return configured("NEXT_PUBLIC_AUTH_ISSUER_URL");
}

export function canonicalAuthClientId(): string | null {
  return configured("NEXT_PUBLIC_AUTH_CLIENT_ID");
}

export function canonicalAuthAudience(): string | null {
  return configured("NEXT_PUBLIC_AUTH_AUDIENCE");
}

export function canonicalAuthConfigured(): boolean {
  return (
    canonicalAuthIssuer() !== null &&
    canonicalAuthClientId() !== null &&
    canonicalAuthAudience() !== null
  );
}

export function canonicalAuthClient(): BrowserAuthClient {
  const issuerUrl = canonicalAuthIssuer();
  const clientId = canonicalAuthClientId();
  if (issuerUrl === null || clientId === null || canonicalAuthAudience() === null) {
    throw new Error(
      "NEXT_PUBLIC_AUTH_ISSUER_URL, NEXT_PUBLIC_AUTH_CLIENT_ID, and NEXT_PUBLIC_AUTH_AUDIENCE are required",
    );
  }

  return new BrowserAuthClient({
    issuerUrl,
    clientId,
    redirectUri: `${window.location.origin}/auth/callback`,
    scopes: [
      "openid",
      "profile",
      "email",
      "ledger:read",
      "ledger:write",
      "invoice:approve",
      "tax:read",
      "tax:write",
      "media:read",
      "media:write",
      "copilot:write",
    ],
  });
}

export async function beginCanonicalSignIn(): Promise<void> {
  const verifier = browserGenerateCodeVerifier();
  const challenge = await browserGenerateCodeChallengeAsync(verifier);
  const state = crypto.randomUUID();
  sessionStorage.setItem(AUTH_PKCE_VERIFIER_STORAGE_KEY, verifier);
  sessionStorage.setItem(AUTH_STATE_STORAGE_KEY, state);

  const audience = canonicalAuthAudience();
  const authorizationUrl = canonicalAuthClient().createAuthorizationUrl({
    codeChallenge: challenge,
    state,
    resource: audience ?? undefined,
  });
  window.location.assign(authorizationUrl);
}

export interface CanonicalTenantMapping {
  tenant_id: string;
  label: string;
  scopes: string[];
}

export async function fetchCanonicalTenantMappings(
  token: string,
): Promise<{ tenant_mappings: CanonicalTenantMapping[]; active_tenant_context: string }> {
  const graphqlUrl = process.env.NEXT_PUBLIC_GRAPHQL_URL ?? "http://localhost:8101/graphql";
  const response = await fetch(`${graphqlUrl.replace(/\/graphql\/?$/, "")}/auth/tenants`, {
    headers: { Authorization: `Bearer ${token}` },
  });
  if (!response.ok) {
    throw new Error(`tenant discovery failed (${response.status})`);
  }
  return (await response.json()) as {
    tenant_mappings: CanonicalTenantMapping[];
    active_tenant_context: string;
  };
}

export function storeCanonicalTokens(tokens: {
  access_token: string;
  refresh_token?: string;
}): void {
  localStorage.setItem(AUTH_TOKEN_STORAGE_KEY, tokens.access_token);
  if (tokens.refresh_token) {
    sessionStorage.setItem(AUTH_REFRESH_TOKEN_STORAGE_KEY, tokens.refresh_token);
  }
}

/** Decode a JWT's base64url payload into a claims object, or `null`. */
function decodeTokenPayload(token: string): Record<string, unknown> | null {
  const payloadSegment = token.split(".")[1];
  if (payloadSegment === undefined || payloadSegment.length === 0) {
    return null;
  }
  let base64 = payloadSegment.replace(/-/g, "+").replace(/_/g, "/");
  const remainder = base64.length % 4;
  if (remainder === 2) {
    base64 += "==";
  } else if (remainder === 3) {
    base64 += "=";
  } else if (remainder === 1) {
    return null;
  }
  try {
    const binary = atob(base64);
    const bytes = Uint8Array.from(binary, (char) => char.charCodeAt(0));
    const parsed: unknown = JSON.parse(new TextDecoder().decode(bytes));
    return typeof parsed === "object" && parsed !== null
      ? (parsed as Record<string, unknown>)
      : null;
  } catch {
    return null;
  }
}

/**
 * Read the access token's `exp` claim as epoch milliseconds. Returns `null`
 * for opaque or undecodable tokens — renewal then defers to the server's 401
 * path rather than guessing client-side.
 */
export function readTokenExpiry(token: string): number | null {
  const exp = decodeTokenPayload(token)?.exp;
  return typeof exp === "number" && Number.isFinite(exp) ? exp * 1000 : null;
}

/**
 * Exchange the held refresh token for a new canonical session. The issuer
 * rotates refresh tokens, so the refreshed pair is persisted before the new
 * access token is returned.
 */
export async function refreshCanonicalSession(): Promise<string> {
  const refreshToken = sessionStorage.getItem(AUTH_REFRESH_TOKEN_STORAGE_KEY);
  if (refreshToken === null || refreshToken === "") {
    throw new Error("No refresh token is held");
  }
  const audience = canonicalAuthAudience();
  const tokens = await canonicalAuthClient().refresh({
    refreshToken,
    resource: audience ?? undefined,
  });
  if (typeof tokens.access_token !== "string" || tokens.access_token.length === 0) {
    throw new Error("Issuer returned no access token");
  }
  storeCanonicalTokens(tokens);
  return tokens.access_token;
}

/** Clear every stored credential (bearer, refresh token, in-flight PKCE state). */
export function signOutCanonical(): void {
  try {
    localStorage.removeItem(AUTH_TOKEN_STORAGE_KEY);
  } catch {
    // Restricted-storage contexts: the in-memory state still clears.
  }
  try {
    sessionStorage.removeItem(AUTH_REFRESH_TOKEN_STORAGE_KEY);
    sessionStorage.removeItem(AUTH_STATE_STORAGE_KEY);
    sessionStorage.removeItem(AUTH_PKCE_VERIFIER_STORAGE_KEY);
  } catch {
    // Same as above.
  }
}
