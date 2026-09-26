import { runtimeConfig } from "./runtime-config";

const tokenKey = "ledgermind.access_token";
const verifierKey = "ledgermind.pkce_verifier";
const stateKey = "ledgermind.oauth_state";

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

export async function exchangeCallback(code: string, verifier: string): Promise<void> {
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
  localStorage.setItem(tokenKey, result.access_token);
  sessionStorage.removeItem(verifierKey);
  sessionStorage.removeItem(stateKey);
}
