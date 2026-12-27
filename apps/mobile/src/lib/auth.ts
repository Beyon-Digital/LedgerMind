/**
 * OAuth PKCE sign-in via expo-auth-session. Tokens live ONLY in
 * expo-secure-store — never AsyncStorage. AsyncStorage holds non-secret
 * prefs (theme, last workspace) only.
 */

import { AppState, Platform } from "react-native";
import * as SecureStore from "expo-secure-store";
import * as AuthSession from "expo-auth-session";
import * as WebBrowser from "expo-web-browser";

import { authConfigured, runtimeConfig, setLocalServerUrl } from "./config";
import {
  isLocalPairingSession,
  normalizeLocalServerUrl,
  type LocalPairingSession,
} from "./local-server";
import { clearWorkspace } from "./workspace";

WebBrowser.maybeCompleteAuthSession();

const TOKEN_KEY = "ledgermind.access_token";
const RENEWAL_KEY = "ledgermind.renewal";
/** Renew this long before the access token runs out. */
const RENEW_EARLY_MS = 60_000;
/** A renewal with no answer after this long counts as unanswered. */
const RENEW_TIMEOUT_MS = 20_000;
/** How soon an unanswered renewal is tried again, doubling up to the second. */
const RETRY_FIRST_MS = 5_000;
const RETRY_MOST_MS = 60_000;

/** What keeps a session going. Native only: the web export is a preview. */
export interface Renewal {
  refreshToken: string;
  /** When the access token runs out (epoch ms); null when not stated. */
  expiresAt: number | null;
}

// expo-secure-store has no web implementation; the web static export exists
// for QA/preview only, so it falls back to localStorage there. Native targets
// keep SecureStore exclusively.
const store = {
  get(): Promise<string | null> {
    if (Platform.OS === "web") {
      return Promise.resolve(window.localStorage.getItem(TOKEN_KEY));
    }
    return SecureStore.getItemAsync(TOKEN_KEY);
  },
  set(value: string): Promise<void> {
    if (Platform.OS === "web") {
      window.localStorage.setItem(TOKEN_KEY, value);
      return Promise.resolve();
    }
    return SecureStore.setItemAsync(TOKEN_KEY, value);
  },
  remove(): Promise<void> {
    if (Platform.OS === "web") {
      window.localStorage.removeItem(TOKEN_KEY);
      return Promise.resolve();
    }
    return SecureStore.deleteItemAsync(TOKEN_KEY);
  },
};
const RETURN_URL_SCHEME = "ledgermind";

let cachedToken: string | null = null;
let cachedRenewal: Renewal | null = null;
/** The renewal under way, and the token it sent. */
let renewing: { token: string; promise: Promise<string | null> } | null = null;
let retry: ReturnType<typeof setTimeout> | null = null;
let retryMs = RETRY_FIRST_MS;
let sessionVersion = 0;
let restoreAllowed = true;
let writes: Promise<void> = Promise.resolve();
const listeners = new Set<() => void>();

/** Secure storage writes run one at a time, in the order asked. */
function queue(work: () => Promise<void>): Promise<void> {
  const write = writes.catch(() => undefined).then(work);
  writes = write;
  return write;
}

async function saveRenewal(renewal: Renewal | null): Promise<void> {
  if (Platform.OS === "web") return;
  if (renewal)
    await SecureStore.setItemAsync(RENEWAL_KEY, JSON.stringify(renewal));
  // A failed removal must not stop the sign-out or sign-in around it.
  else
    await Promise.resolve(SecureStore.deleteItemAsync(RENEWAL_KEY)).catch(
      () => undefined,
    );
}

async function loadRenewal(): Promise<Renewal | null> {
  if (Platform.OS === "web") return null;
  try {
    const kept = JSON.parse(
      (await SecureStore.getItemAsync(RENEWAL_KEY)) ?? "null",
    ) as Partial<Renewal> | null;
    return typeof kept?.refreshToken === "string"
      ? {
          refreshToken: kept.refreshToken,
          expiresAt: typeof kept.expiresAt === "number" ? kept.expiresAt : null,
        }
      : null;
  } catch {
    return null;
  }
}

function renewalFrom(response: {
  refreshToken?: string;
  expiresIn?: number;
}): Renewal | null {
  if (!response.refreshToken) return null;
  return {
    refreshToken: response.refreshToken,
    expiresAt:
      typeof response.expiresIn === "number"
        ? Date.now() + response.expiresIn * 1000
        : null,
  };
}

function writeSession(
  value: string | null,
  renewal: Renewal | null = null,
): Promise<void> {
  return queue(async () => {
    await saveRenewal(renewal);
    await (value === null ? store.remove() : store.set(value));
  });
}

export function authSessionVersion(): number {
  return sessionVersion;
}

export function onAuthChange(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

function emit(): void {
  for (const listener of listeners) listener();
}

/** Restore the persisted session token — call once at boot. */
export async function restoreSession(): Promise<string | null> {
  if (!restoreAllowed) return cachedToken;
  const version = sessionVersion;
  try {
    await writes.catch(() => undefined);
    const stored = await store.get();
    if (version !== sessionVersion) return cachedToken;
    let token = stored;
    let server: string | null = null;
    if (stored?.startsWith("{")) {
      const local = JSON.parse(stored) as {
        kind?: unknown;
        server?: unknown;
        session?: unknown;
      };
      if (
        !__DEV__ ||
        local.kind !== "local-pair-v1" ||
        typeof local.server !== "string" ||
        !isLocalPairingSession(local.session)
      )
        throw new Error("Invalid local session");
      server = normalizeLocalServerUrl(local.server);
      token = local.session.token;
    }
    // The secure envelope binds an existing bearer to its original endpoint.
    // Never obtain this endpoint from the editable AsyncStorage preference.
    setLocalServerUrl(server);
    const renewal = token && !server ? await loadRenewal() : null;
    if (version !== sessionVersion) return cachedToken;
    cachedToken = token;
    cachedRenewal = renewal;
  } catch {
    if (version !== sessionVersion) return cachedToken;
    setLocalServerUrl(null);
    cachedToken = null;
    cachedRenewal = null;
  }
  emit();
  return cachedToken;
}

export function readAccessToken(): string | null {
  return cachedToken;
}

/** Persist a token issued outside the OIDC exchange (the dev-auth
 * `/dev/token` email-code seam) — same slot + notify as `exchangeCode`. */
export async function acceptToken(
  token: string,
  renewal: Renewal | null = null,
): Promise<void> {
  const version = ++sessionVersion;
  await writeSession(token, renewal);
  if (version !== sessionVersion)
    throw new Error("Sign-in changed. Try again.");
  clearWorkspace();
  setLocalServerUrl(null);
  restoreAllowed = true;
  stopRetrying();
  cachedToken = token;
  cachedRenewal = renewal;
  emit();
}

/** The session has run out and the server cannot be asked for a new one. The
 * person is still signed in; nothing can be sent until there is an answer. A
 * `TypeError`, like any request that got no answer. */
class NoAnswer extends TypeError {
  constructor() {
    super("Can’t reach the server.");
    this.name = "NoAnswer";
  }
}

function runsOut(within = 0): boolean {
  const expiresAt = cachedRenewal?.expiresAt;
  return expiresAt != null && Date.now() >= expiresAt - within;
}

/** The access token to send, renewed first when it is about to run out. One
 * that has run out is never returned: with no connection this rejects. */
export async function freshAccessToken(): Promise<string | null> {
  const underWay =
    renewing !== null && renewing.token === cachedRenewal?.refreshToken;
  if (underWay || runsOut(RENEW_EARLY_MS))
    try {
      await renewSession();
    } catch (error) {
      if (runsOut()) throw error;
    }
  return cachedToken;
}

/** Trade the refresh token for a new session; everyone asking at once shares
 * one trade. Null when the server refused or there is nothing to trade.
 * Rejects when there was no answer: the session is kept and tried again. */
export function renewSession(): Promise<string | null> {
  const renewal = cachedRenewal;
  if (!renewal) return Promise.resolve(null);
  if (renewing?.token === renewal.refreshToken) return renewing.promise;
  const flight = {
    token: renewal.refreshToken,
    promise: renew(renewal).finally(() => {
      if (renewing === flight) renewing = null;
    }),
  };
  renewing = flight;
  return flight.promise;
}

/** The app is in front again: renew now if that is due or was left undone. */
export async function resumeSession(): Promise<void> {
  if (retry === null && !runsOut(RENEW_EARLY_MS)) return;
  retryMs = RETRY_FIRST_MS;
  await renewSession().catch(() => null);
}

function stopRetrying(): void {
  if (retry !== null) clearTimeout(retry);
  retry = null;
  retryMs = RETRY_FIRST_MS;
}

/** Nothing tells the app that the connection is back, so it asks. In the
 * background it waits for `resumeSession`. */
function retryLater(): void {
  if (retry !== null) clearTimeout(retry);
  retry = setTimeout(() => {
    if (AppState.currentState === "background") return;
    void renewSession().catch(() => null);
  }, retryMs);
  retryMs = Math.min(retryMs * 2, RETRY_MOST_MS);
}

/** What the server said to a refresh token: a session, `null` when it refused,
 * or `NoAnswer` when it is not known whether it even arrived. */
async function trade(
  refreshToken: string,
): Promise<{ token: string; renewal: Renewal } | null> {
  const config = runtimeConfig();
  const gaveUp = new AbortController();
  const timer = setTimeout(() => gaveUp.abort(), RENEW_TIMEOUT_MS);
  try {
    const response = await fetch(discovery().tokenEndpoint!, {
      method: "POST",
      headers: {
        accept: "application/json",
        "content-type": "application/x-www-form-urlencoded",
      },
      body: new URLSearchParams({
        grant_type: "refresh_token",
        client_id: config.authClientId ?? "",
        refresh_token: refreshToken,
        ...(config.authAudience ? { resource: config.authAudience } : {}),
      }).toString(),
      signal: gaveUp.signal,
    });
    if ([400, 401, 403].includes(response.status)) return null;
    if (!response.ok) throw new NoAnswer();
    const body = (await response.json()) as {
      access_token?: unknown;
      refresh_token?: unknown;
      expires_in?: unknown;
    } | null;
    const renewal = renewalFrom({
      refreshToken:
        typeof body?.refresh_token === "string"
          ? body.refresh_token
          : undefined,
      expiresIn:
        typeof body?.expires_in === "number" ? body.expires_in : undefined,
    });
    return typeof body?.access_token === "string" && renewal
      ? { token: body.access_token, renewal }
      : null;
  } catch {
    throw new NoAnswer();
  } finally {
    clearTimeout(timer);
  }
}

/** A refresh token works once. It is kept until the server answers: when an
 * answer is lost it may already be used, and then the next try is refused. */
async function renew(renewal: Renewal): Promise<string | null> {
  const version = sessionVersion;
  let next: Awaited<ReturnType<typeof trade>>;
  try {
    next = await trade(renewal.refreshToken);
  } catch (error) {
    if (version !== sessionVersion) return null;
    retryLater();
    throw error;
  }
  if (version !== sessionVersion) {
    if (next) revoke(next.renewal.refreshToken);
    return null;
  }
  stopRetrying();
  if (!next) {
    const over = runsOut();
    cachedRenewal = null;
    await queue(() => saveRenewal(null)).catch(() => undefined);
    // With time left the server decides, at the next request.
    if (over && version === sessionVersion) await signOut();
    return null;
  }
  // The old token is used up, so the new session holds even if it could not be
  // stored; then only a restart asks for a sign-in.
  await writeSession(next.token, next.renewal).catch(() => undefined);
  if (version !== sessionVersion) return null;
  cachedToken = next.token;
  cachedRenewal = next.renewal;
  emit();
  return cachedToken;
}

/** Best effort: an unreachable server must not keep someone signed in. */
function revoke(refreshToken: string): void {
  void Promise.resolve()
    .then(() =>
      AuthSession.revokeAsync(
        { token: refreshToken, clientId: runtimeConfig().authClientId! },
        discovery(),
      ),
    )
    .catch(() => undefined);
}

/** Keep endpoint and token together in SecureStore so restart cannot send
 * the bearer to a different server selected through a non-secret preference. */
export async function acceptLocalPairingSession(
  server: string,
  session: LocalPairingSession,
  expectedVersion: number,
): Promise<void> {
  if (!__DEV__)
    throw new Error("Local pairing is available in development builds only.");
  if (expectedVersion !== sessionVersion)
    throw new Error("Sign-in changed. Generate a new pairing code.");
  const endpoint = normalizeLocalServerUrl(server);
  if (!isLocalPairingSession(session))
    throw new Error("The Mac returned an invalid pairing session.");
  const version = ++sessionVersion;
  await writeSession(
    JSON.stringify({ kind: "local-pair-v1", server: endpoint, session }),
  );
  if (version !== sessionVersion)
    throw new Error("Sign-in changed. Generate a new pairing code.");
  clearWorkspace();
  setLocalServerUrl(endpoint);
  restoreAllowed = true;
  stopRetrying();
  cachedRenewal = null;
  cachedToken = session.token;
  emit();
}

export async function signOut(): Promise<void> {
  sessionVersion += 1;
  restoreAllowed = false;
  stopRetrying();
  const renewal = cachedRenewal;
  cachedToken = null;
  cachedRenewal = null;
  setLocalServerUrl(null);
  clearWorkspace();
  emit();
  try {
    await writeSession(null);
  } catch {
    /* ignore */
  }
  if (renewal) revoke(renewal.refreshToken);
}

const discovery = (): AuthSession.DiscoveryDocument => {
  const issuer = (
    runtimeConfig().authIssuerUrl ?? "https://issuer.invalid"
  ).replace(/\/$/, "");
  return {
    authorizationEndpoint: `${issuer}/oauth/authorize`,
    tokenEndpoint: `${issuer}/oauth/token`,
    revocationEndpoint: `${issuer}/oauth/revoke`,
  };
};

/** Where the sign-in page sends a phone back to: the app's own id, which iOS and
 * Android both hand to this app. The auth service takes no other kind of app
 * address (RFC 8252, 7.1), so not `ledgermind://`. */
const NATIVE_RETURN = "app.ledgermind.mobile:/";

export function redirectUri(): string {
  return Platform.OS === "web"
    ? AuthSession.makeRedirectUri({ scheme: RETURN_URL_SCHEME })
    : NATIVE_RETURN;
}

/** Build the PKCE auth request config — pair with `useAuthRequest`. */
export function authRequestConfig(): {
  config: AuthSession.AuthRequestConfig;
  discoveryDoc: AuthSession.DiscoveryDocument;
} | null {
  if (!authConfigured()) {
    // useAuthRequest can't take null — a placeholder that never fires.
    return {
      config: {
        clientId: "unconfigured",
        redirectUri: redirectUri(),
        responseType: AuthSession.ResponseType.Code,
        scopes: ["openid"],
        usePKCE: false,
      },
      discoveryDoc: discovery(),
    };
  }
  const config = runtimeConfig();
  return {
    config: {
      clientId: config.authClientId!,
      redirectUri: redirectUri(),
      responseType: AuthSession.ResponseType.Code,
      scopes: [
        "openid",
        "profile",
        "email",
        "ledger:read",
        "ledger:write",
        "tax:read",
        "tax:write",
        "media:read",
        "media:write",
        "workspace:read",
        "workspace:write",
        "invoice:approve",
        "copilot:write",
      ],
      usePKCE: true,
      extraParams: config.authAudience ? { resource: config.authAudience } : {},
    },
    discoveryDoc: discovery(),
  };
}

/** Exchange the authorization code for the access token and persist it in
 * SecureStore. */
type CodeRequest = Pick<AuthSession.AuthRequest, "codeVerifier">;
const exchanges = new WeakMap<CodeRequest, Map<string, Promise<void>>>();

/** Share code exchanges across effect remounts. Codes are single-use, while
 * every still-mounted consumer must receive the same completion. */
export function exchangeCode(
  request: CodeRequest,
  code: string,
): Promise<void> {
  let codes = exchanges.get(request);
  if (!codes) {
    codes = new Map();
    exchanges.set(request, codes);
  }
  const existing = codes.get(code);
  if (existing) return existing;
  const completion = exchangeAndPersistCode(request, code);
  codes.set(code, completion);
  return completion;
}

async function exchangeAndPersistCode(
  request: CodeRequest,
  code: string,
): Promise<void> {
  if (!code || !request.codeVerifier)
    throw new Error("This sign-in is incomplete or expired. Start again.");
  const config = runtimeConfig();
  const tokenResponse = await AuthSession.exchangeCodeAsync(
    {
      clientId: config.authClientId!,
      code,
      redirectUri: redirectUri(),
      extraParams: {
        code_verifier: request.codeVerifier,
        ...(config.authAudience ? { resource: config.authAudience } : {}),
      },
    },
    discovery(),
  );
  if (!tokenResponse.accessToken)
    throw new Error(
      "The identity provider returned no session. Try signing in again.",
    );
  await acceptToken(tokenResponse.accessToken, renewalFrom(tokenResponse));
}
