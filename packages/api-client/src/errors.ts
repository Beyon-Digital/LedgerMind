export type ApiErrorKind =
  | "validation" // 400
  | "unauthenticated" // 401
  | "forbidden" // 403
  | "not_found" // 404 — stale/missing entity
  | "conflict" // 409 — optimistic/version/idempotency conflict
  | "throttled" // 429
  | "server" // 5xx
  | "network";

/** Structured REST error — `kind` preserves the status semantics callers
 * must distinguish (e.g. a 409 keeps the draft instead of clearing it).
 * `code`/`nextAction` carry the v2 `{error:{code,reason,next_action}}`
 * envelope when the server sent one (undefined on v1/plain-text errors). */
export class ApiError extends Error {
  constructor(
    readonly status: number,
    readonly kind: ApiErrorKind,
    message: string,
    readonly code?: string,
    readonly nextAction?: string,
  ) {
    super(message);
    this.name = "ApiError";
  }
}

export function errorKind(status: number): ApiErrorKind {
  switch (status) {
    case 400:
      return "validation";
    case 401:
      return "unauthenticated";
    case 403:
      return "forbidden";
    case 404:
      return "not_found";
    case 409:
      return "conflict";
    case 429:
      return "throttled";
    default:
      return status >= 500 ? "server" : "network";
  }
}
