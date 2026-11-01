import { authSessionId, noteAccessRejected, recoverAccessTokenAfter401 } from "./auth-session";

function ensureActive(signal: AbortSignal | null | undefined): void {
  if (signal?.aborted) throw new DOMException("The request was cancelled", "AbortError");
}

/** The shared client has already captured tenant/book scope and registered
 * cancellation. Recover a rejected read once without rebuilding that scope.
 * Mutations retain their original response and caller-owned recovery path. */
export const sessionFetch: typeof fetch = async (input, init) => {
  const request = typeof Request !== "undefined" && input instanceof Request ? input : null;
  const target = input instanceof URL ? input.href : input;
  const method = (init?.method ?? request?.method ?? "GET").toUpperCase();
  const headers = new Headers(init?.headers ?? request?.headers);
  const signal = init?.signal ?? request?.signal;
  const wired = { ...init, headers };
  const sessionId = authSessionId();
  const authorization = headers.get("authorization");
  const token = authorization?.startsWith("Bearer ") ? authorization.slice(7).trim() : null;
  ensureActive(signal);
  const response = await fetch(target, wired);
  if (response.status !== 401 || !token) return response;
  ensureActive(signal);
  if (authSessionId() !== sessionId) return response;

  if (method !== "GET" && method !== "HEAD") {
    // A 401 is not permission to repeat a money command, upload, or run.
    // Mark the session for the next preflight; never retry this request.
    try {
      await noteAccessRejected(token, sessionId);
    } catch {
      // Session bookkeeping must preserve the original HTTP failure, never
      // become a network error that financial recovery could retry.
    }
    ensureActive(signal);
    return response;
  }

  let recovered: string | null;
  try {
    recovered = await recoverAccessTokenAfter401(token, sessionId);
  } catch {
    ensureActive(signal);
    return response;
  }
  ensureActive(signal);
  if (!recovered || recovered === token || authSessionId() !== sessionId) return response;
  const retryHeaders = new Headers(headers);
  retryHeaders.set("authorization", `Bearer ${recovered}`);
  void response.body?.cancel().catch(() => undefined);
  return fetch(target, { ...wired, headers: retryHeaders });
};
