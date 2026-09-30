/**
 * Platform adapter the client calls for everything environment-specific.
 * apps/web wires localStorage token + runtime-config base URL + the
 * workspace-switch abort registry; apps/mobile wires SecureStore token +
 * AsyncStorage tenant + expo/fetch (SSE-capable).
 */
export interface ClientEnvironment {
  /** Base URL of the LedgerMind REST perimeter, e.g. "http://localhost:8000".
   * A function lets the env resolve lazily (web runtime config is fetched
   * during boot, after module evaluation). */
  apiBaseUrl: string | (() => string);
  /** Current bearer token, or null when signed out. May be async (SecureStore). */
  getAccessToken: () => string | null | Promise<string | null>;
  /** Explicitly active tenant — sent as `x-tenant-id` when set. */
  getTenantId: () => string | null | Promise<string | null>;
  /** Register a request controller so a workspace switch can abort in-flight reads. */
  registerAbortController?: (controller: AbortController) => void;
  /** Release the registration once the body is fully consumed. */
  releaseAbortController?: (controller: AbortController) => void;
  /** Custom fetch — e.g. expo/fetch on React Native for streaming support. */
  fetchImpl?: typeof fetch;
}

let current: ClientEnvironment | null = null;

/** Install the platform environment once at app boot (before any request). */
export function configureClientEnvironment(env: ClientEnvironment): void {
  current = env;
}

export function clientEnvironment(): ClientEnvironment {
  if (!current) {
    throw new Error(
      "@finops/api-client: configureClientEnvironment() has not been called. " +
        "Wire apiBaseUrl/getAccessToken/getTenantId during app boot.",
    );
  }
  return current;
}

/** Test hook — restore the unconfigured state between suites. */
export function resetClientEnvironment(): void {
  current = null;
}
