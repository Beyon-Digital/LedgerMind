import Constants from "expo-constants";

export interface MobileRuntimeConfig {
  /** REST perimeter base URL, e.g. "https://api.ledgermind.app". */
  apiBaseUrl: string;
  /** OAuth issuer + client for PKCE sign-in. */
  authIssuerUrl: string | null;
  authClientId: string | null;
  authAudience: string | null;
}

interface ExtraConfig {
  apiBaseUrl?: string;
  authIssuerUrl?: string;
  authClientId?: string;
  authAudience?: string;
}

const extra = (Constants.expoConfig?.extra ?? {}) as ExtraConfig;

function fromEnv(name: string): string | null {
  const value = process.env[`EXPO_PUBLIC_${name}`];
  return value && value.length > 0 ? value : null;
}

let cached: MobileRuntimeConfig | null = null;

/** Cleartext localhost is a dev-build convenience only — production builds
 * must name their API host explicitly (EXPO_PUBLIC_API_BASE_URL or
 * app.json `extra.apiBaseUrl`) rather than silently fall back to http. */
function defaultApiBaseUrl(): string {
  if (__DEV__) return "http://localhost:8000";
  throw new Error(
    "Set EXPO_PUBLIC_API_BASE_URL or app.json extra.apiBaseUrl — " +
      "no API host is bundled into production builds.",
  );
}

export function runtimeConfig(): MobileRuntimeConfig {
  if (cached) return cached;
  cached = {
    apiBaseUrl:
      fromEnv("API_BASE_URL") ?? extra.apiBaseUrl ?? defaultApiBaseUrl(),
    authIssuerUrl: fromEnv("AUTH_ISSUER_URL") ?? extra.authIssuerUrl ?? null,
    authClientId: fromEnv("AUTH_CLIENT_ID") ?? extra.authClientId ?? null,
    authAudience: fromEnv("AUTH_AUDIENCE") ?? extra.authAudience ?? null,
  };
  return cached;
}

export function authConfigured(): boolean {
  const config = runtimeConfig();
  return !!(config.authIssuerUrl && config.authClientId);
}
