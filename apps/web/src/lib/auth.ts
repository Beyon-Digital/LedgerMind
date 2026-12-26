import { desktop } from "./desktop";
import { isLocalRuntime, runtimeConfig } from "./runtime-config";
import { navigate } from "./router";
import { validateOAuthCallback } from "./oauth-token-contract";
import { protect, unprotect } from "./session-vault";
import {
  acceptWebSession,
  consumeLogoutCallback,
  endWebSession,
  pendingRevocations,
  readSessionAccessToken,
  revokePending,
  sessionEpoch,
  type OAuthTokenResponse,
  type SignOutResult,
} from "./auth-session";

const tokenKey = "ledgermind.access_token";
const verifierKey = "ledgermind.pkce_verifier";
const stateKey = "ledgermind.oauth_state";
const intentKey = "ledgermind.auth_intent";
const startedKey = "ledgermind.oauth_started";
const returnKey = "ledgermind.after_sign_in";
const epochKey = "ledgermind.oauth_started_epoch";
const callbackLifetimeMs = 10 * 60 * 1000;

function hasUnsafePathCharacter(value: string): boolean {
  return (
    value.includes("\\") || Array.from(value).some((character) => character.charCodeAt(0) <= 32)
  );
}

/** Only return to the app, including its query/fragment, never to an issuer
 * or another sign-in screen. Validate stored values again when consumed. */
export function safeAuthReturnPath(value: string | null): string | null {
  if (!value || !/^\/app(?:\/|$|[?#])/.test(value) || hasUnsafePathCharacter(value)) return null;
  try {
    const url = new URL(value, window.location.origin);
    const decodedPath = decodeURIComponent(url.pathname);
    if (
      url.origin !== window.location.origin ||
      hasUnsafePathCharacter(decodedPath) ||
      !/^\/app(?:\/|$)/.test(decodedPath) ||
      /^\/app\/(?:sign-in|verify-code)(?:\/|$)/.test(decodedPath)
    )
      return null;
    return `${url.pathname}${url.search}${url.hash}`;
  } catch {
    return null;
  }
}

export function rememberAuthReturnPath(value: string): void {
  const path = safeAuthReturnPath(value);
  if (path) sessionStorage.setItem(returnKey, path);
}

const chooseWorkspacePath = "/app/choose-workspace";

/** Where a finished sign-in lands. Onboarding is never a destination in itself:
 * the workspace choice sends only an account with no workspace on to it. */
export function consumeAuthReturnPath(fallback = chooseWorkspacePath): string {
  const path = safeAuthReturnPath(sessionStorage.getItem(returnKey));
  sessionStorage.removeItem(returnKey);
  const destination = path ?? safeAuthReturnPath(fallback) ?? chooseWorkspacePath;
  return /^\/app\/onboarding(?:\/|$|[?#])/.test(destination) ? chooseWorkspacePath : destination;
}

export function readAccessToken(): string | null {
  return readSessionAccessToken();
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

/** The desktop app's own link when the sign-in goes through the person's
 * browser. On this computer it always does: the page's address changes with the
 * port, so the sign-in service could never know it. */
function browserLink(): string | null {
  const link = desktop.info()?.signIn;
  return link && (isLocalRuntime() || runtimeConfig().desktopSignIn) ? link : null;
}

/** Whether a sign-in leaves this page where it is and goes on in the browser. */
export function signsInWithBrowser(): boolean {
  return browserLink() !== null;
}

function redirectUri(): string {
  return browserLink() ?? `${window.location.origin}/auth/callback`;
}

async function startAuthorization(intent: "sign-in" | "cloud"): Promise<void> {
  const config = runtimeConfig();
  if (!authConfigured())
    throw new Error(
      "Single sign-on is unavailable. Ask your workspace administrator to enable it.",
    );
  if (intent === "sign-in" && pendingRevocations()) await revokePending();
  const verifier = encode(crypto.getRandomValues(new Uint8Array(32)).buffer);
  const challenge = encode(
    await crypto.subtle.digest("SHA-256", new TextEncoder().encode(verifier)),
  );
  const state = crypto.randomUUID();
  // Sealed: the verifier proves this page started the sign-in, so it is never kept readable.
  sessionStorage.setItem(verifierKey, await protect(verifier, verifierKey));
  sessionStorage.setItem(stateKey, state);
  sessionStorage.setItem(startedKey, String(Date.now()));
  sessionStorage.setItem(epochKey, await protect(sessionEpoch(), epochKey));
  if (intent === "cloud") sessionStorage.setItem(intentKey, intent);
  else sessionStorage.removeItem(intentKey);
  const params = new URLSearchParams({
    response_type: "code",
    client_id: config.authClientId,
    redirect_uri: redirectUri(),
    scope:
      "openid profile email ledger:read ledger:write tax:read tax:write media:read media:write workspace:read workspace:write invoice:approve copilot:write",
    code_challenge: challenge,
    code_challenge_method: "S256",
    state,
    resource: config.authAudience,
  });
  window.location.assign(`${config.authIssuerUrl.replace(/\/$/, "")}/oauth/authorize?${params}`);
}

export function beginSignIn(): Promise<void> {
  return startAuthorization("sign-in");
}

function clearAuthorization(): void {
  sessionStorage.removeItem(verifierKey);
  sessionStorage.removeItem(stateKey);
  sessionStorage.removeItem(startedKey);
  sessionStorage.removeItem(intentKey);
  sessionStorage.removeItem(epochKey);
}

function finishSignOut(result: SignOutResult): void {
  if (sessionEpoch() !== result.epoch || readAccessToken()) return;
  if (result.endSessionUrl) window.location.assign(result.endSessionUrl);
  else navigate("/app/sign-in");
}

export async function signOut(): Promise<void> {
  clearAuthorization();
  sessionStorage.removeItem(returnKey);
  finishSignOut(await endWebSession());
}

export async function retrySignOut(): Promise<void> {
  finishSignOut(await revokePending());
}

export async function consumeCallback(): Promise<{
  code: string;
  state: string;
  verifier: string;
} | null> {
  const query = new URLSearchParams(window.location.search);
  const code = query.get("code");
  const state = query.get("state");
  const verifier = await savedVerifier();
  if (!state || !verifier || state !== sessionStorage.getItem(stateKey)) {
    clearAuthorization();
    return null;
  }
  const started = sessionStorage.getItem(startedKey);
  if (
    started &&
    (!Number.isFinite(Number(started)) || Date.now() - Number(started) > callbackLifetimeMs)
  ) {
    clearAuthorization();
    throw new Error("This sign-in has expired. Start again to get a fresh secure connection.");
  }
  if (query.has("error")) {
    clearAuthorization();
    throw new Error(
      query.get("error") === "access_denied"
        ? "Sign-in was cancelled. You can try again when you’re ready."
        : "Your identity provider could not complete sign-in. Try again.",
    );
  }
  if (!code) {
    clearAuthorization();
    return null;
  }
  return { code, state, verifier };
}

/** The verifier this page saved when it started the sign-in, or null when it is
 * missing or cannot be opened (for example, saved by an older version). */
async function savedVerifier(): Promise<string | null> {
  const sealed = sessionStorage.getItem(verifierKey);
  if (!sealed) return null;
  try {
    return await unprotect(sealed, verifierKey);
  } catch {
    return null;
  }
}

/** The sign-out generation this page saw when it started the sign-in, or null
 * when none was saved. It is kept sealed like the verifier, so what gates the
 * exchange cannot be read or swapped as plain text. */
async function savedEpoch(): Promise<string | null> {
  const sealed = sessionStorage.getItem(epochKey);
  if (!sealed) return null;
  try {
    return await unprotect(sealed, epochKey);
  } catch {
    return null;
  }
}

/** Mark the in-flight sign-in as a Cloud AI connect so the callback knows
 * the resulting token authorizes `/local/cloud/connect`, not the API. */
export async function beginCloudConnect(): Promise<void> {
  await startAuthorization("cloud");
}

export function consumeAuthIntent(): string | null {
  const intent = sessionStorage.getItem(intentKey);
  sessionStorage.removeItem(intentKey);
  return intent;
}

async function exchangeToken(code: string, verifier: string): Promise<OAuthTokenResponse> {
  const config = runtimeConfig();
  const body = new URLSearchParams({
    grant_type: "authorization_code",
    client_id: config.authClientId,
    code,
    code_verifier: verifier,
    redirect_uri: redirectUri(),
    resource: config.authAudience,
  });
  const controller = new AbortController();
  const timer = window.setTimeout(() => controller.abort(), 10_000);
  try {
    const response = await fetch(`${config.authIssuerUrl.replace(/\/$/, "")}/oauth/token`, {
      method: "POST",
      headers: { "Content-Type": "application/x-www-form-urlencoded" },
      credentials: "omit",
      cache: "no-store",
      redirect: "error",
      signal: controller.signal,
      body,
    });
    if (!response.ok)
      throw new Error(
        response.status === 400 || response.status === 401
          ? "This sign-in has expired or was already used. Start again."
          : "Your identity provider is unavailable. Try signing in again shortly.",
      );
    const result = (await response.json()) as OAuthTokenResponse;
    if (!result || typeof result.access_token !== "string" || !result.access_token)
      throw new Error("The identity provider returned no access token. Start sign-in again.");
    return result;
  } catch (error) {
    if (controller.signal.aborted)
      throw new Error("The sign-in service did not respond in time. Start sign-in again.");
    if (error instanceof TypeError || error instanceof SyntaxError)
      throw new Error("Your identity provider is unavailable. Start sign-in again.");
    throw error;
  } finally {
    window.clearTimeout(timer);
  }
}

/** Hand the callback's code to the local runtime, which exchanges it, keeps the
 * tokens and renews them (`POST /api/v1/local/cloud/sign-in`): they never reach
 * this page. The API bearer token is untouched; it stays the local session's. */
export async function completeCloudConnect(code: string, verifier: string): Promise<void> {
  const redirect_uri = redirectUri();
  clearAuthorization();
  const response = await fetch("/api/v1/local/cloud/sign-in", {
    method: "POST",
    headers: {
      "content-type": "application/json",
      authorization: `Bearer ${readAccessToken() ?? ""}`,
    },
    body: JSON.stringify({ code, code_verifier: verifier, redirect_uri }),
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
  cloud?: { connected?: boolean; expired?: boolean; model?: string };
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

/** Connect the person's own model: an address that speaks the OpenAI API, or
 * Anthropic's. The local runtime keeps the key; a model on this computer needs
 * none. */
export async function connectModel({
  baseUrl,
  model,
  key,
}: {
  baseUrl: string;
  model: string;
  key: string;
}): Promise<void> {
  const url = baseUrl.trim();
  const onThisComputer = /^http:\/\/(127\.0\.0\.1|localhost|\[::1\])(:\d+)?(\/|$)/.test(url);
  const token = key.trim() || (onThisComputer ? "local" : "");
  if (!token) throw new Error("Enter the API key.");
  const response = await fetch("/api/v1/local/cloud/connect", {
    method: "POST",
    headers: {
      "content-type": "application/json",
      authorization: `Bearer ${readAccessToken() ?? ""}`,
    },
    body: JSON.stringify({ token, base_url: url, model: model.trim() }),
  });
  if (!response.ok) {
    const body = (await response.json().catch(() => ({}))) as { error?: { message?: string } };
    throw new Error(body.error?.message ?? `The model could not be connected (${response.status})`);
  }
}

export async function disconnectCloud(): Promise<void> {
  await fetch("/api/v1/local/cloud/disconnect", {
    method: "POST",
    headers: { authorization: `Bearer ${readAccessToken() ?? ""}` },
  });
}

export async function exchangeCallback(code: string, verifier: string): Promise<void> {
  const expectedEpoch = (await savedEpoch()) ?? sessionEpoch();
  const config = runtimeConfig();
  const expectedBinding = {
    issuer: config.authIssuerUrl.replace(/\/$/, ""),
    client: config.authClientId,
    resource: config.authAudience,
  };
  const tokens = await exchangeToken(code, verifier);
  validateOAuthCallback(tokens, expectedBinding);
  await acceptWebSession(tokens, expectedEpoch, expectedBinding);
  clearAuthorization();
}

let callbackCompletion: { url: string; promise: Promise<string> } | null = null;

/** All mounted callback consumers subscribe to the same exchange. A boolean
 * claim loses navigation after StrictMode cleans up its first effect. */
export function finishAuthCallback(): Promise<string> {
  const url = window.location.href;
  if (callbackCompletion?.url === url) return callbackCompletion.promise;
  const promise = (async () => {
    try {
      const logoutReturn = consumeLogoutCallback();
      if (logoutReturn) return logoutReturn;
      const callback = await consumeCallback();
      if (!callback) throw new Error("This sign-in link is incomplete or expired. Start again.");
      const intent = consumeAuthIntent();
      if (intent === "cloud") {
        await completeCloudConnect(callback.code, callback.verifier);
        return "/app/settings";
      }
      await exchangeCallback(callback.code, callback.verifier);
      return consumeAuthReturnPath();
    } catch (error) {
      clearAuthorization();
      throw error;
    }
  })();
  callbackCompletion = { url, promise };
  return promise;
}
