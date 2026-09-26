export interface RuntimeConfig {
  apiBaseUrl: string;
  graphqlUrl: string;
  websocketUrl: string;
  authIssuerUrl: string;
  authClientId: string;
  authAudience: string;
  /** Set by the local runtime's `/runtime-config.json` — the app is being
   * served by `ledgermind-local`/Tauri against the embedded stack. */
  local?: boolean;
  /** Same as `local` but scoped to the packaged Tauri shell. */
  desktop?: boolean;
}

const defaults: RuntimeConfig = {
  apiBaseUrl: "http://localhost:8101",
  graphqlUrl: "http://localhost:8101/graphql",
  websocketUrl: "ws://localhost:8101/ws/chat",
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
    graphqlUrl: injected.graphqlUrl ?? env.VITE_GRAPHQL_URL ?? defaults.graphqlUrl,
    websocketUrl: injected.websocketUrl ?? env.VITE_WS_URL ?? defaults.websocketUrl,
    authIssuerUrl: injected.authIssuerUrl ?? env.VITE_AUTH_ISSUER_URL ?? defaults.authIssuerUrl,
    authClientId: injected.authClientId ?? env.VITE_AUTH_CLIENT_ID ?? defaults.authClientId,
    authAudience: injected.authAudience ?? env.VITE_AUTH_AUDIENCE ?? defaults.authAudience,
    local: injected.local,
    desktop: injected.desktop,
  };
}

export function isLocalRuntime(): boolean {
  return Boolean(runtimeConfig().local || runtimeConfig().desktop);
}

export async function loadRuntimeConfig(): Promise<RuntimeConfig> {
  if (typeof window !== "undefined") {
    try {
      const response = await fetch("/runtime-config.json", { cache: "no-store" });
      if (response.ok) {
        const loaded = (await response.json()) as Partial<RuntimeConfig>;
        window.__LEDGERMIND_CONFIG__ = loaded;
      }
    } catch {
      // Build-time Vite defaults remain valid for local development.
    }
  }
  return runtimeConfig();
}
