/**
 * OAuth PKCE sign-in via expo-auth-session. Tokens live ONLY in
 * expo-secure-store — never AsyncStorage. AsyncStorage holds non-secret
 * prefs (theme, last workspace) only.
 */

import { Platform } from "react-native";
import * as SecureStore from "expo-secure-store";
import * as AuthSession from "expo-auth-session";
import * as WebBrowser from "expo-web-browser";

import { authConfigured, runtimeConfig } from "./config";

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
const listeners = new Set<() => void>();

export function onAuthChange(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

function emit(): void {
  for (const listener of listeners) listener();
}

/** Restore the persisted session token — call once at boot. */
export async function restoreSession(): Promise<string | null> {
  try {
    cachedToken = await store.get();
  } catch {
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
  cachedToken = token;
  await store.set(token);
  emit();
}

export async function signOut(): Promise<void> {
  cachedToken = null;
  try {
    await store.remove();
  } catch {
    /* ignore */
  }
  emit();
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
export async function exchangeCode(
  request: AuthSession.AuthRequest,
  code: string,
): Promise<void> {
  const config = runtimeConfig();
  const tokenResponse = await AuthSession.exchangeCodeAsync(
    {
      clientId: config.authClientId!,
      code,
      redirectUri: redirectUri(),
      extraParams: request.codeVerifier
        ? { code_verifier: request.codeVerifier }
        : {},
    },
    discovery(),
  );
  cachedToken = tokenResponse.accessToken;
  await store.set(tokenResponse.accessToken);
  emit();
}
