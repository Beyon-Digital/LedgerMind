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
let sessionVersion = 0;
let restoreAllowed = true;
let writes: Promise<void> = Promise.resolve();
const listeners = new Set<() => void>();

function writeSession(value: string | null): Promise<void> {
  const write = writes
    .catch(() => undefined)
    .then(() => (value === null ? store.remove() : store.set(value)));
  writes = write;
  return write;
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
    cachedToken = token;
  } catch {
    if (version !== sessionVersion) return cachedToken;
    setLocalServerUrl(null);
    cachedToken = null;
  }
  emit();
  return cachedToken;
}

export function readAccessToken(): string | null {
  return cachedToken;
}

/** Persist a token issued outside the OIDC exchange (the dev-auth
 * `/dev/token` email-code seam) — same slot + notify as `exchangeCode`. */
export async function acceptToken(token: string): Promise<void> {
  const version = ++sessionVersion;
  await writeSession(token);
  if (version !== sessionVersion)
    throw new Error("Sign-in changed. Try again.");
  clearWorkspace();
  setLocalServerUrl(null);
  restoreAllowed = true;
  cachedToken = token;
  emit();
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
  cachedToken = session.token;
  emit();
}

export async function signOut(): Promise<void> {
  sessionVersion += 1;
  restoreAllowed = false;
  cachedToken = null;
  setLocalServerUrl(null);
  clearWorkspace();
  emit();
  try {
    await writeSession(null);
  } catch {
    /* ignore */
  }
}

const discovery = (): AuthSession.DiscoveryDocument => {
  const issuer = (
    runtimeConfig().authIssuerUrl ?? "https://issuer.invalid"
  ).replace(/\/$/, "");
  return {
    authorizationEndpoint: `${issuer}/oauth/authorize`,
    tokenEndpoint: `${issuer}/oauth/token`,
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
  await acceptToken(tokenResponse.accessToken);
}
