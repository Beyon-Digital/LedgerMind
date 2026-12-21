import { withBase } from "./base";
import { useSyncExternalStore } from "react";

import { adminConfig, devToken } from "./config";

/**
 * OAuth authorization-code + PKCE sign-in and sign-out for the platform admin console.
 *
 * Storage rules:
 *  - access token and id token: memory and sessionStorage (never localStorage), so they are
 *    gone when the tab closes.
 *  - refresh token, if the authorization server returns one: memory only. The console does
 *    not use it to renew sessions; it is held solely so sign-out can revoke it.
 *  - PKCE verifier and state: sessionStorage for the round trip only.
 *
 * Nothing in this file logs, and no token is ever put in a URL except the ID token as
 * `id_token_hint` on the end-session redirect (an ID token, not an access token).
 */

const tokenKey = "ledgermind.admin.access_token";
const idTokenKey = "ledgermind.admin.id_token";
const verifierKey = "ledgermind.admin.pkce_verifier";
const stateKey = "ledgermind.admin.oauth_state";
const startedKey = "ledgermind.admin.oauth_started";
const expiredKey = "ledgermind.admin.session_expired";
/** Non-secret flag so a toast can survive the round trip through the end-session redirect. */
const unconfirmedKey = "ledgermind.admin.signout_unconfirmed";
const callbackLifetimeMs = 10 * 60 * 1000;

export const AUTH_CHANNEL = "ledgermind-admin-auth";
export const SIGNED_OUT_STATE = "signed-out";
const REVOKE_TIMEOUT_MS = 3_000;

export class AuthError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "AuthError";
  }
}

function storage(): Storage | null {
  try {
    return window.sessionStorage;
  } catch {
    return null;
  }
}

function readStored(key: string): string | null {
  try {
    return storage()?.getItem(key) ?? null;
  } catch {
    return null;
  }
}

function writeStored(key: string, value: string): void {
  try {
    storage()?.setItem(key, value);
  } catch {
    // Storage can be blocked (private mode). The in-memory value still works.
  }
}

function removeStored(key: string): void {
  try {
    storage()?.removeItem(key);
  } catch {
    // Nothing to clear.
  }
}

// ---- Session state ------------------------------------------------------------------

let memoryToken: string | null = null;
let memoryIdToken: string | null = null;
let memoryRefreshToken: string | null = null;
let signingOut = false;
let notice: "signed-out" | null = null;
const listeners = new Set<() => void>();
const clearedListeners = new Set<() => void>();

function emit(): void {
  for (const listener of listeners) listener();
}

export function getAccessToken(): string | null {
  // Once sign-out starts the token must not authorise anything else, including queries
  // that are still unwinding.
  if (signingOut || notice === "signed-out") return null;
  const dev = devToken();
  if (dev) return dev;
  if (memoryToken) return memoryToken;
  memoryToken = readStored(tokenKey);
  return memoryToken;
}

function getIdToken(): string | null {
  return memoryIdToken ?? readStored(idTokenKey);
}

function setSession(session: { access: string; id: string | null; refresh: string | null }): void {
  memoryToken = session.access;
  writeStored(tokenKey, session.access);
  memoryIdToken = session.id;
  if (session.id) writeStored(idTokenKey, session.id);
  else removeStored(idTokenKey);
  memoryRefreshToken = session.refresh;
  removeStored(expiredKey);
  notice = null;
  emit();
}

function clearAuthorization(): void {
  removeStored(verifierKey);
  removeStored(stateKey);
  removeStored(startedKey);
}

/** Drop every credential and in-flight sign-in value, in memory and in sessionStorage. */
function wipeLocalState(): void {
  memoryToken = null;
  memoryIdToken = null;
  memoryRefreshToken = null;
  removeStored(tokenKey);
  removeStored(idTokenKey);
  removeStored(expiredKey);
  clearAuthorization();
}

/**
 * Clear local credentials without any network call and tell listeners (the query cache
 * registers one) so no authenticated data outlives the session. Used by sign-out and by tests.
 */
export function clearLocalSession(): void {
  wipeLocalState();
  signingOut = false;
  notice = null;
  for (const listener of clearedListeners) listener();
  emit();
}

/** Register a callback that runs whenever local session state has been cleared. */
export function onSessionCleared(listener: () => void): () => void {
  clearedListeners.add(listener);
  return () => {
    clearedListeners.delete(listener);
  };
}

/** The API rejected the token (401). Drop it and tell the sign-in screen why. */
export function expireSession(): void {
  if (devToken() || signingOut || notice === "signed-out") return;
  memoryToken = null;
  memoryIdToken = null;
  memoryRefreshToken = null;
  removeStored(tokenKey);
  removeStored(idTokenKey);
  clearAuthorization();
  writeStored(expiredKey, "1");
  for (const listener of clearedListeners) listener();
  emit();
}

export function sessionExpired(): boolean {
  return readStored(expiredKey) === "1";
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** Reactive access token for components. */
export function useAccessToken(): string | null {
  return useSyncExternalStore(subscribe, getAccessToken, () => null);
}

export type AuthPhase = "active" | "signing-out" | "signed-out";

function currentPhase(): AuthPhase {
  return signingOut ? "signing-out" : notice === "signed-out" ? "signed-out" : "active";
}

/** `signing-out` while revocation runs, `signed-out` once this tab has ended its session. */
export function useAuthPhase(): AuthPhase {
  return useSyncExternalStore(subscribe, currentPhase, () => "active");
}

// ---- Sign-out -------------------------------------------------------------------------

export interface SignOutOptions {
  /**
   * Skip the admin API revoke call. Used from the "not an administrator" screen, where the
   * endpoint is known to answer 403 for this account.
   */
  skipAdminRevoke?: boolean;
  /** Another tab already signed out: clear this tab and revoke its own tokens, no redirect. */
  remote?: boolean;
}

export interface SignOutResult {
  /** The server confirmed the revocation (admin API or authorization server). */
  revocationConfirmed: boolean;
  /** The browser is being sent to the authorization server to end its own session. */
  redirected: boolean;
}

type Navigator = (url: string) => void;
let assignLocation: Navigator = (url) => window.location.assign(url);

/** Test seam: replace the full-page navigation. Pass nothing to restore the default. */
export function setLocationAssign(navigator?: Navigator): void {
  assignLocation = navigator ?? ((url) => window.location.assign(url));
}

async function post(
  url: string,
  init: { headers?: Record<string, string>; body?: URLSearchParams },
): Promise<Response | null> {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), REVOKE_TIMEOUT_MS);
  try {
    return await fetch(url, {
      method: "POST",
      credentials: "omit",
      cache: "no-store",
      redirect: "error",
      signal: controller.signal,
      ...init,
    });
  } catch {
    // Offline, blocked, timed out: sign-out continues locally.
    return null;
  } finally {
    clearTimeout(timer);
  }
}

/** 1. Ask the admin API to revoke the presenting token. 204 or 401 (already revoked) both count. */
async function revokeAtApi(accessToken: string): Promise<boolean> {
  const response = await post(`${adminConfig().apiUrl}/api/v2/admin/session/revoke`, {
    headers: { Authorization: `Bearer ${accessToken}` },
  });
  return response !== null && (response.status === 204 || response.status === 401);
}

/** 2. RFC 7009 revocation at the authorization server. Always 200 when it understood. */
async function revokeAtProvider(
  token: string,
  hint: "access_token" | "refresh_token",
): Promise<boolean> {
  const { authIssuerUrl, authClientId } = adminConfig();
  const response = await post(`${authIssuerUrl}/oauth/revoke`, {
    headers: { "Content-Type": "application/x-www-form-urlencoded" },
    body: new URLSearchParams({ token, token_type_hint: hint, client_id: authClientId }),
  });
  return response !== null && response.ok;
}

export function endSessionUrl(idToken: string): string {
  const { authIssuerUrl } = adminConfig();
  const params = new URLSearchParams({
    id_token_hint: idToken,
    post_logout_redirect_uri: redirectUri(),
    state: SIGNED_OUT_STATE,
  });
  return `${authIssuerUrl}/oauth/end_session?${params}`;
}

let signOutRun: Promise<SignOutResult> | null = null;
const tabId = Math.random().toString(36).slice(2);

function openChannel(): BroadcastChannel | null {
  if (typeof BroadcastChannel === "undefined") return null;
  try {
    return new BroadcastChannel(AUTH_CHANNEL);
  } catch {
    return null;
  }
}

function announceSignOut(): void {
  const channel = openChannel();
  if (!channel) return;
  try {
    channel.postMessage({ type: "signed-out", from: tabId });
  } catch {
    // Other tabs fall back to the API rejecting their revoked token.
  } finally {
    channel.close();
  }
}

/**
 * Sign out of this device and revoke the session on the servers.
 *
 *  1. POST /api/v2/admin/session/revoke with the bearer token (3 s).
 *  2. POST {issuer}/oauth/revoke for the access token, then for a refresh token if held.
 *  3. Clear every local credential and the query cache, then tell the other tabs.
 *  4. Navigate to {issuer}/oauth/end_session with the ID token as hint, or show the
 *     signed-out screen here when there is no ID token.
 *
 * Failures in 1 and 2 never block 3 and 4. Concurrent calls share one run, and calling it
 * with no session is a safe local clear.
 */
export function signOut(options: SignOutOptions = {}): Promise<SignOutResult> {
  signOutRun ??= runSignOut(options).finally(() => {
    signOutRun = null;
  });
  return signOutRun;
}

async function runSignOut(options: SignOutOptions): Promise<SignOutResult> {
  const accessToken = memoryToken ?? readStored(tokenKey);
  const idToken = getIdToken();
  const refreshToken = memoryRefreshToken;
  // Bypass token from the dev server only (null in production builds): there is no
  // real session to revoke, so just return to the sign-in flow.
  const hasSession = accessToken !== null && devToken() === null;

  // Hide authenticated UI at once; the captured tokens below finish the revocation.
  signingOut = true;
  emit();

  let apiOk = false;
  let providerOk = false;
  try {
    if (hasSession && accessToken) {
      if (!options.remote && !options.skipAdminRevoke) apiOk = await revokeAtApi(accessToken);
      providerOk = await revokeAtProvider(accessToken, "access_token");
      if (refreshToken) {
        providerOk = (await revokeAtProvider(refreshToken, "refresh_token")) && providerOk;
      }
    }
  } finally {
    wipeLocalState();
    signingOut = false;
    for (const listener of clearedListeners) listener();
  }

  const revocationConfirmed = !hasSession || apiOk || providerOk;
  if (!options.remote) announceSignOut();

  const redirect = !options.remote && hasSession && idToken !== null;
  // A redirect unloads this page, so the notice rides along as a non-secret flag.
  if (!revocationConfirmed && redirect) writeStored(unconfirmedKey, "1");
  notice = redirect ? null : "signed-out";
  emit();
  if (redirect && idToken) {
    try {
      assignLocation(endSessionUrl(idToken));
    } catch {
      notice = "signed-out";
      emit();
      return { revocationConfirmed, redirected: false };
    }
  }
  return { revocationConfirmed, redirected: redirect };
}

/**
 * Follow sign-outs from other tabs. Returns the cleanup function. The other tab already
 * revoked the shared server-side session, so this tab clears itself and revokes its own
 * tokens quietly.
 */
export function listenForRemoteSignOut(): () => void {
  const channel = openChannel();
  if (!channel) return () => undefined;
  const handler = (event: MessageEvent) => {
    const data = event.data as { type?: unknown; from?: unknown } | null;
    if (data?.type !== "signed-out" || data.from === tabId) return;
    // Only a tab that still holds a session has anything to clear.
    if (!(memoryToken ?? readStored(tokenKey))) return;
    void signOut({ remote: true });
  };
  channel.addEventListener("message", handler);
  return () => {
    channel.removeEventListener("message", handler);
    channel.close();
  };
}

/** True once, after a sign-out whose revocation the server did not confirm. */
export function takeUnconfirmedNotice(): boolean {
  const flagged = readStored(unconfirmedKey) === "1";
  if (flagged) removeStored(unconfirmedKey);
  return flagged;
}

/** Leave the signed-out screen for the sign-in screen. */
export function dismissSignedOut(): void {
  notice = null;
  emit();
}

/** `?state=signed-out` with no authorization code: the end-session redirect has returned. */
export function isSignedOutCallback(search: string): boolean {
  const query = new URLSearchParams(search);
  return query.get("state") === SIGNED_OUT_STATE && !query.has("code") && !query.has("error");
}

// ---- Sign-in --------------------------------------------------------------------------

export function base64Url(bytes: ArrayBuffer | Uint8Array): string {
  const view = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
  let binary = "";
  for (const byte of view) binary += String.fromCharCode(byte);
  return btoa(binary).replaceAll("+", "-").replaceAll("/", "_").replaceAll("=", "");
}

export function redirectUri(): string {
  return `${window.location.origin}${withBase("/auth/callback")}`;
}

export async function buildAuthorizationUrl(): Promise<string> {
  const config = adminConfig();
  const verifier = base64Url(crypto.getRandomValues(new Uint8Array(32)));
  const challenge = base64Url(
    await crypto.subtle.digest("SHA-256", new TextEncoder().encode(verifier)),
  );
  const state = crypto.randomUUID();
  writeStored(verifierKey, verifier);
  writeStored(stateKey, state);
  writeStored(startedKey, String(Date.now()));
  const params = new URLSearchParams({
    response_type: "code",
    client_id: config.authClientId,
    redirect_uri: redirectUri(),
    scope: config.scope,
    code_challenge: challenge,
    code_challenge_method: "S256",
    state,
    resource: config.authAudience,
  });
  return `${config.authIssuerUrl}/oauth/authorize?${params}`;
}

export async function beginSignIn(): Promise<void> {
  const url = await buildAuthorizationUrl();
  notice = null;
  assignLocation(url);
}

export interface CallbackValues {
  code: string;
  verifier: string;
}

/**
 * Validate the redirect from the authorization server. The state must match the value
 * stored when sign-in began; any mismatch, expiry or error clears the stored values.
 */
export function readCallback(search: string): CallbackValues {
  const query = new URLSearchParams(search);
  const state = query.get("state");
  const expectedState = readStored(stateKey);
  const verifier = readStored(verifierKey);
  if (!state || !expectedState || !verifier || state !== expectedState) {
    clearAuthorization();
    throw new AuthError(
      "This sign-in link is incomplete or does not match your request. Start again.",
    );
  }
  const started = Number(readStored(startedKey));
  if (!Number.isFinite(started) || Date.now() - started > callbackLifetimeMs) {
    clearAuthorization();
    throw new AuthError("This sign-in has expired. Start again.");
  }
  if (query.has("error")) {
    clearAuthorization();
    throw new AuthError(
      query.get("error") === "access_denied"
        ? "Sign-in was cancelled. You can try again."
        : "The identity provider could not complete sign-in. Try again.",
    );
  }
  const code = query.get("code");
  if (!code) {
    clearAuthorization();
    throw new AuthError("This sign-in link is incomplete. Start again.");
  }
  return { code, verifier };
}

interface TokenResponse {
  access_token?: unknown;
  id_token?: unknown;
  refresh_token?: unknown;
}

function nonEmptyString(value: unknown): string | null {
  return typeof value === "string" && value ? value : null;
}

export async function exchangeCode({ code, verifier }: CallbackValues): Promise<void> {
  const config = adminConfig();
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
    const response = await fetch(`${config.authIssuerUrl}/oauth/token`, {
      method: "POST",
      headers: { "Content-Type": "application/x-www-form-urlencoded" },
      credentials: "omit",
      cache: "no-store",
      redirect: "error",
      signal: controller.signal,
      body,
    });
    if (!response.ok) {
      throw new AuthError(
        response.status === 400 || response.status === 401
          ? "This sign-in has expired or was already used. Start again."
          : "The identity provider is unavailable. Try again shortly.",
      );
    }
    const result = (await response.json()) as TokenResponse;
    const access = nonEmptyString(result.access_token);
    if (!access) {
      throw new AuthError("The identity provider returned no access token. Start again.");
    }
    clearAuthorization();
    setSession({
      access,
      id: nonEmptyString(result.id_token),
      refresh: nonEmptyString(result.refresh_token),
    });
  } catch (error) {
    clearAuthorization();
    if (error instanceof AuthError) throw error;
    throw new AuthError(
      controller.signal.aborted
        ? "The sign-in service did not respond in time. Start again."
        : "The identity provider is unavailable. Try again shortly.",
    );
  } finally {
    window.clearTimeout(timer);
  }
}

/** Run the whole callback: validate, exchange, store. Resolves once the token is set. */
export async function completeSignIn(search: string): Promise<void> {
  await exchangeCode(readCallback(search));
}
