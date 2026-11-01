import { clientEnvironment } from "./env";
import { ApiError, errorKind } from "./errors";

export interface CallOptions {
  /** Query-manager cancellation signal — forwarded to fetch. The internal
   * workspace-abort controller always applies in addition. */
  signal?: AbortSignal;
  /** Extra request headers merged after init headers — e.g. the v2
   * command-scope headers `x-entity-id` / `x-book-id` the server resolves
   * into RequestSelection. Auth/tenant headers still win if repeated. */
  headers?: Record<string, string>;
}

interface WiredRequest {
  init: RequestInit;
  url: string;
}

interface ErrorDetail {
  detail: string;
  code?: string;
  nextAction?: string;
}

/** Extracts the human-readable detail plus the v2 structured envelope
 * `{error:{code,reason,next_action}}` when present. v1 bodies (`error` as a
 * string, or `{error:{message}}`) still resolve to `detail` only. */
async function readErrorDetail(response: Response): Promise<ErrorDetail> {
  try {
    const body = (await response.json()) as {
      error?:
        | {
            message?: unknown;
            code?: unknown;
            reason?: unknown;
            next_action?: unknown;
          }
        | string;
    };
    if (typeof body?.error === "string") return { detail: body.error };
    if (body?.error && typeof body.error === "object") {
      const { code, reason, next_action: nextAction, message } = body.error;
      if (typeof reason === "string") {
        return {
          detail: typeof code === "string" ? `[${code}] ${reason}` : reason,
          code: typeof code === "string" ? code : undefined,
          nextAction: typeof nextAction === "string" ? nextAction : undefined,
        };
      }
      if (typeof message === "string")
        return {
          detail: message,
          code: typeof code === "string" ? code : undefined,
          nextAction: typeof nextAction === "string" ? nextAction : undefined,
        };
    }
  } catch {
    // non-JSON error body — fall through to the status-only message
  }
  return { detail: "" };
}

/** Transport failures (DNS, refused, reset) surface as ApiError 'network' —
 * callers can distinguish them from HTTP errors; aborts pass through so
 * query cancellation still works. */
function networkOrRethrow(e: unknown): never {
  if (e instanceof DOMException && e.name === "AbortError") throw e;
  if (e instanceof ApiError) throw e;
  throw new ApiError(
    0,
    "network",
    e instanceof Error ? e.message : "Network request failed",
  );
}

async function throwApiError(response: Response): Promise<never> {
  const { detail, code, nextAction } = await readErrorDetail(response);
  throw new ApiError(
    response.status,
    errorKind(response.status),
    detail
      ? `${detail} (${response.status})`
      : `Could not load live data (${response.status}).`,
    code,
    nextAction,
  );
}

/** Auth + `x-tenant-id` headers and the two abort sources (workspace-switch
 * registry + caller signal) wired into one controller. `release()` must be
 * called once the body is consumed — the registration is what lets a
 * workspace switch abort the in-flight read. */
async function wireRequest(
  path: string,
  init: RequestInit,
  options: CallOptions,
): Promise<WiredRequest & { release: () => void }> {
  const env = clientEnvironment();
  const controller = new AbortController();
  // Two abort sources funnel into one controller: the workspace-switch
  // registry (below) AND the caller's signal (TanStack Query cancellation).
  const abort = () => controller.abort(options.signal?.reason);
  if (options.signal?.aborted) abort();
  else options.signal?.addEventListener("abort", abort, { once: true });
  env.registerAbortController?.(controller);
  const release = () => {
    env.releaseAbortController?.(controller);
  };
  const ensureActive = () => {
    if (controller.signal.aborted)
      throw new DOMException("The request was cancelled", "AbortError");
  };
  try {
    ensureActive();
    const headers = new Headers(init.headers);
    for (const [k, v] of Object.entries(options.headers ?? {}))
      headers.set(k, v);
    if (init.body && !headers.has("content-type"))
      headers.set("content-type", "application/json");
    // Capture the workspace before authentication can wait for a refresh.
    // Its controller is already registered, so a switch/sign-out while
    // waiting cancels this request instead of sending it under a new tenant.
    const tenantId = await env.getTenantId();
    ensureActive();
    const token = await env.getAccessToken();
    ensureActive();
    if (token) headers.set("authorization", `Bearer ${token}`);
    if (tenantId) headers.set("x-tenant-id", tenantId);
    const baseUrl =
      typeof env.apiBaseUrl === "function" ? env.apiBaseUrl() : env.apiBaseUrl;
    return {
      init: { ...init, headers, signal: controller.signal },
      url: `${baseUrl}${path}`,
      release,
    };
  } catch (error) {
    options.signal?.removeEventListener("abort", abort);
    release();
    ensureActive();
    throw error;
  }
}

function doFetch(wired: WiredRequest): Promise<Response> {
  const env = clientEnvironment();
  return (env.fetchImpl ?? fetch)(wired.url, wired.init);
}

/** The tenant-scoped JSON request used by every typed client — also exported
 * for sibling clients so auth/tenant/abort wiring has ONE home. */
export async function requestJson<T>(
  path: string,
  init: RequestInit = {},
  options: CallOptions = {},
): Promise<T> {
  const wired = await wireRequest(path, init, options);
  // The controller stays registered until the BODY is consumed — a workspace
  // switch during decode must still abort, or the stale payload (e.g. a
  // copilot session id) could land on the new workspace.
  try {
    const response = await doFetch(wired).catch(networkOrRethrow);
    if (!response.ok) await throwApiError(response);
    return (await response.json()) as T;
  } finally {
    wired.release();
  }
}

export interface StreamedResponse {
  response: Response;
  /** Unregister the workspace-abort source — call when the stream closes. */
  release: () => void;
}

/** `request` for streaming endpoints (SSE): returns the raw Response once
 * headers pass, keeping the workspace-abort registration alive until the
 * caller releases it. `allowStatuses` statuses return normally (their body
 * still needs parsing — e.g. a 409 carrying a payload). */
export async function apiFetch(
  path: string,
  init: RequestInit = {},
  options: CallOptions & { allowStatuses?: number[] } = {},
): Promise<StreamedResponse> {
  const wired = await wireRequest(path, init, options);
  try {
    const response = await doFetch(wired).catch(networkOrRethrow);
    if (
      !response.ok &&
      !(options.allowStatuses ?? []).includes(response.status)
    ) {
      await throwApiError(response);
    }
    return { response, release: wired.release };
  } catch (e) {
    wired.release();
    throw e;
  }
}

/** Raw-body helpers shared by media upload/download (non-JSON bodies). */
export async function rawRequest(
  path: string,
  init: RequestInit,
  options: CallOptions = {},
): Promise<Response> {
  const wired = await wireRequest(path, init, options);
  try {
    const response = await doFetch(wired).catch(networkOrRethrow);
    if (!response.ok) await throwApiError(response);
    return response;
  } finally {
    wired.release();
  }
}
