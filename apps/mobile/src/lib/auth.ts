/**
 * OAuth PKCE sign-in via expo-auth-session. Tokens live ONLY in
 * expo-secure-store — never AsyncStorage. AsyncStorage holds non-secret
 * prefs (theme, last workspace) only.
 */

import { Platform } from "react-native";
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
let renewing: Promise<string | null> | null = null;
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
  cachedToken = token;
  cachedRenewal = renewal;
  emit();
}

/** The access token to send, renewed first when it is about to run out. */
export async function freshAccessToken(): Promise<string | null> {
  if (renewing) await renewing;
  const expiresAt = cachedRenewal?.expiresAt;
  if (expiresAt != null && Date.now() >= expiresAt - RENEW_EARLY_MS)
    await renewSession();
  return cachedToken;
}

/** Trade the refresh token for a new session; everyone asking at once shares
 * one trade. Null when it cannot be done. */
export function renewSession(): Promise<string | null> {
  renewing ??= renew().finally(() => {
    renewing = null;
  });
  return renewing;
}

/** A refresh token works once, so it is dropped before it is sent and never sent
 * again after an unclear answer (as on web). */
async function renew(): Promise<string | null> {
  const renewal = cachedRenewal;
  if (!renewal) return null;
  const version = sessionVersion;
  cachedRenewal = null;
  try {
    await queue(() => saveRenewal(null));
    const config = runtimeConfig();
    const next = await AuthSession.refreshAsync(
      {
        clientId: config.authClientId!,
        refreshToken: renewal.refreshToken,
        extraParams: config.authAudience
          ? { resource: config.authAudience }
          : {},
      },
      discovery(),
    );
    const replacement = renewalFrom(next);
    if (!next.accessToken || !replacement) return null;
    if (version !== sessionVersion) {
      revoke(replacement.refreshToken);
      return null;
    }
    await writeSession(next.accessToken, replacement);
    if (version !== sessionVersion) return null;
    cachedToken = next.accessToken;
    cachedRenewal = replacement;
    emit();
    return cachedToken;
  } catch {
    return null;
  }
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
  cachedRenewal = null;
  cachedToken = session.token;
  emit();
}

export async function signOut(): Promise<void> {
  sessionVersion += 1;
  restoreAllowed = false;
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

export function redirectUri(): string {
  return AuthSession.makeRedirectUri({ scheme: RETURN_URL_SCHEME });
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
