/** Runtime configuration from Vite env, with the local-development defaults. */

export interface AdminConfig {
  apiUrl: string;
  authIssuerUrl: string;
  authClientId: string;
  authAudience: string;
  scope: string;
}

function read(value: unknown, fallback: string): string {
  return typeof value === "string" && value.trim() ? value.trim() : fallback;
}

export function adminConfig(): AdminConfig {
  const env = import.meta.env;
  return {
    apiUrl: read(env.VITE_API_URL, "http://localhost:8101").replace(/\/$/, ""),
    authIssuerUrl: read(env.VITE_AUTH_ISSUER_URL, "http://127.0.0.1:8001").replace(/\/$/, ""),
    authClientId: read(env.VITE_AUTH_CLIENT_ID, "ledgermind-admin-local"),
    authAudience: read(env.VITE_AUTH_AUDIENCE, "http://127.0.0.1:8001/control-plane/v1"),
    scope: "openid profile email platform:admin",
  };
}

/**
 * Development-only sign-in bypass. `import.meta.env.DEV` is replaced with the literal
 * `false` in `vite build`, so the branch and the token are removed from production
 * bundles. The value is read here and nowhere else.
 */
export function devToken(): string | null {
  if (!import.meta.env.DEV) return null;
  const token = import.meta.env.VITE_ADMIN_DEV_TOKEN;
  return typeof token === "string" && token.trim() ? token.trim() : null;
}
