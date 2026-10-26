import { runtimeConfig } from "./runtime-config";

const tokenKey = "ledgermind.access_token";
const verifierKey = "ledgermind.pkce_verifier";
const stateKey = "ledgermind.oauth_state";
const intentKey = "ledgermind.auth_intent";

export function readAccessToken(): string | null {
  try {
    return localStorage.getItem(tokenKey);
  } catch {
    return null;
  }
}

export function authConfigured(): boolean {
  const config = runtimeConfig();
  return Boolean(config.authIssuerUrl && config.authClientId && config.authAudience);
}

function encode(bytes: ArrayBuffer): string {
  return btoa(String.fromCharCode(...new Uint8Array(bytes)))
    .replaceAll("+", "-")
    .replaceAll("/", "_")
    .replaceAll("=", "");
}

export async function beginSignIn(): Promise<void> {
  const config = runtimeConfig();
  if (!authConfigured()) return;
  const verifier = encode(crypto.getRandomValues(new Uint8Array(32)).buffer);
  const challenge = encode(
    await crypto.subtle.digest("SHA-256", new TextEncoder().encode(verifier)),
  );
  const state = crypto.randomUUID();
  sessionStorage.setItem(verifierKey, verifier);
  sessionStorage.setItem(stateKey, state);
  const params = new URLSearchParams({
    response_type: "code",
    client_id: config.authClientId,
    redirect_uri: `${window.location.origin}/auth/callback`,
    scope:
      "openid profile email ledger:read ledger:write tax:read tax:write media:read media:write copilot:write",
    code_challenge: challenge,
    code_challenge_method: "S256",
    state,
    resource: config.authAudience,
  });
  window.location.assign(`${config.authIssuerUrl.replace(/\/$/, "")}/oauth/authorize?${params}`);
}

export function signOut(): void {
  localStorage.removeItem(tokenKey);
  sessionStorage.removeItem(verifierKey);
  sessionStorage.removeItem(stateKey);
}

export function consumeCallback(): { code: string; state: string; verifier: string } | null {
  const query = new URLSearchParams(window.location.search);
  const code = query.get("code");
  const state = query.get("state");
  const verifier = sessionStorage.getItem(verifierKey);
  if (!code || !state || !verifier || state !== sessionStorage.getItem(stateKey)) return null;
  return { code, state, verifier };
}

/** Mark the in-flight sign-in as a Cloud AI connect so the callback knows
 * the resulting token authorizes `/local/cloud/connect`, not the API. */
export async function beginCloudConnect(): Promise<void> {
  sessionStorage.setItem(intentKey, "cloud");
  await beginSignIn();
}

export function consumeAuthIntent(): string | null {
  const intent = sessionStorage.getItem(intentKey);
  sessionStorage.removeItem(intentKey);
  return intent;
}

async function exchangeToken(code: string, verifier: string): Promise<string> {
  const config = runtimeConfig();
  const body = new URLSearchParams({
    grant_type: "authorization_code",
    client_id: config.authClientId,
    code,
    code_verifier: verifier,
    redirect_uri: `${window.location.origin}/auth/callback`,
    resource: config.authAudience,
  });
  const response = await fetch(`${config.authIssuerUrl.replace(/\/$/, "")}/oauth/token`, {
    method: "POST",
    headers: { "Content-Type": "application/x-www-form-urlencoded" },
    body,
  });
  if (!response.ok) throw new Error(`Sign in failed (${response.status})`);
  const result = (await response.json()) as { access_token?: string };
  if (!result.access_token) throw new Error("The identity provider returned no access token");
  return result.access_token;
}

/** Exchange the callback code and register the token with the local core
 * (`POST /api/v1/local/cloud/connect`). The API bearer token is untouched —
 * it stays the local session token. */
export async function completeCloudConnect(code: string, verifier: string): Promise<void> {
  const token = await exchangeToken(code, verifier);
  sessionStorage.removeItem(verifierKey);
  sessionStorage.removeItem(stateKey);
  const response = await fetch("/api/v1/local/cloud/connect", {
    method: "POST",
    headers: {
      "content-type": "application/json",
      authorization: `Bearer ${readAccessToken() ?? ""}`,
    },
    body: JSON.stringify({ token }),
  });
  if (!response.ok) {
    const body = (await response.json().catch(() => ({}))) as { error?: { message?: string } };
    throw new Error(body.error?.message ?? `Cloud connect failed (${response.status})`);
  }
}

/** Mint/refresh the loopback session token for the local runtime. A failed
 * mint clears any stale token so the retry gate sees the real state instead
 * of a dead bearer that 401s on every request. */
export async function bootstrapLocalSession(): Promise<void> {
  const controller = new AbortController();
  const timeout = window.setTimeout(() => controller.abort(), 10_000);
  try {
    const response = await fetch("/api/v1/local/session", {
      method: "POST",
      cache: "no-store",
      signal: controller.signal,
    });
    if (!response.ok) throw new Error(`Local session failed (${response.status})`);
    const body = (await response.json()) as { token?: string };
    if (!body.token) throw new Error("Local session returned no token");
    localStorage.setItem(tokenKey, body.token);
  } catch (error) {
    localStorage.removeItem(tokenKey);
    throw error;
  } finally {
    window.clearTimeout(timeout);
  }
}

export interface LocalStatus {
  mode?: string;
  version?: string;
  port?: number;
  data_dir?: string;
  tenant?: { id?: string; label?: string };
  cloud?: { connected?: boolean; model?: string };
  auth_configured?: boolean;
  ocr?: { models_bundled?: boolean };
  media_root?: string;
}

export async function localStatus(): Promise<LocalStatus | null> {
  try {
    const response = await fetch("/api/v1/local/status", {
      headers: { authorization: `Bearer ${readAccessToken() ?? ""}` },
      cache: "no-store",
    });
    if (!response.ok) return null;
    return (await response.json()) as LocalStatus;
  } catch {
    return null;
  }
}

export async function disconnectCloud(): Promise<void> {
  await fetch("/api/v1/local/cloud/disconnect", {
    method: "POST",
    headers: { authorization: `Bearer ${readAccessToken() ?? ""}` },
  });
}

export async function exchangeCallback(code: string, verifier: string): Promise<void> {
  const token = await exchangeToken(code, verifier);
  localStorage.setItem(tokenKey, token);
  sessionStorage.removeItem(verifierKey);
  sessionStorage.removeItem(stateKey);
}
