export interface RuntimeConfig {
  apiBaseUrl: string;
  authIssuerUrl: string;
  authClientId: string;
  authAudience: string;
  /** Set by the local runtime's `/runtime-config.json` — the app is being
   * served by `ledgermind-local`/Tauri against the embedded stack. */
  local?: boolean;
  /** Same as `local` but scoped to the packaged Tauri shell. */
  desktop?: boolean;
  /** A server whose sign-in service knows the desktop app's link: signing in
   * from the desktop app then happens in the person's own browser. */
  desktopSignIn?: boolean;
}

const defaults: RuntimeConfig = {
  apiBaseUrl: "http://localhost:8101",
  authIssuerUrl: "",
  authClientId: "",
  authAudience: "",
};

declare global {
  interface Window {
    __LEDGERMIND_CONFIG__?: Partial<RuntimeConfig>;
  }
}

export function runtimeConfig(): RuntimeConfig {
  const env = import.meta.env as Record<string, string | undefined>;
  const injected = typeof window === "undefined" ? {} : (window.__LEDGERMIND_CONFIG__ ?? {});
  return {
    apiBaseUrl: injected.apiBaseUrl ?? env.VITE_API_URL ?? defaults.apiBaseUrl,
    authIssuerUrl: injected.authIssuerUrl ?? env.VITE_AUTH_ISSUER_URL ?? defaults.authIssuerUrl,
    authClientId: injected.authClientId ?? env.VITE_AUTH_CLIENT_ID ?? defaults.authClientId,
    authAudience: injected.authAudience ?? env.VITE_AUTH_AUDIENCE ?? defaults.authAudience,
    local: injected.local,
    desktop: injected.desktop,
    desktopSignIn: injected.desktopSignIn,
  };
}

export function isLocalRuntime(): boolean {
  return Boolean(runtimeConfig().local || runtimeConfig().desktop);
}

export async function loadRuntimeConfig(): Promise<RuntimeConfig> {
  if (typeof window !== "undefined") {
    const controller = new AbortController();
    const timeout = window.setTimeout(() => controller.abort(), 10_000);
    try {
      const response = await fetch("/runtime-config.json", {
        cache: "no-store",
        signal: controller.signal,
      });
      if (response.ok) {
        const loaded = (await response.json()) as Partial<RuntimeConfig>;
        window.__LEDGERMIND_CONFIG__ = loaded;
      }
    } catch {
      // Build-time Vite defaults remain valid for local development.
    } finally {
      window.clearTimeout(timeout);
    }
  }
  return runtimeConfig();
}
