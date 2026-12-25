import Constants from "expo-constants";

export interface MobileRuntimeConfig {
  /** REST perimeter base URL, e.g. "https://api.ledgerminds.site". */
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

function nonEmpty(value: string | undefined): string | null {
  return value && value.length > 0 ? value : null;
}

let cached: MobileRuntimeConfig | null = null;
let localServerUrl: string | null = null;

/** Called only after a paired session is persisted, or before restoring it. */
export function setLocalServerUrl(value: string | null): void {
  localServerUrl = __DEV__ ? value : null;
}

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
  cached ??= {
    apiBaseUrl:
      nonEmpty(process.env.EXPO_PUBLIC_API_BASE_URL) ??
      extra.apiBaseUrl ??
      defaultApiBaseUrl(),
    authIssuerUrl:
      nonEmpty(process.env.EXPO_PUBLIC_AUTH_ISSUER_URL) ??
      extra.authIssuerUrl ??
      null,
    authClientId:
      nonEmpty(process.env.EXPO_PUBLIC_AUTH_CLIENT_ID) ??
      extra.authClientId ??
      null,
    authAudience:
      nonEmpty(process.env.EXPO_PUBLIC_AUTH_AUDIENCE) ??
      extra.authAudience ??
      null,
  };
  return localServerUrl ? { ...cached, apiBaseUrl: localServerUrl } : cached;
}

export function authConfigured(): boolean {
  const config = runtimeConfig();
  return !!(config.authIssuerUrl && config.authClientId);
}
