import { ApiError, apiFetch, errorKind, requestJson, type CallOptions } from "./accounting-api";

/** Typed client for the durable Copilot REST surface
 * (`/api/v1/copilot/conversations|runs|proposals|models|capabilities`).
 * Mirrors the wire shapes in apps/core/src/copilot/conversations/types.rs —
 * all ids are UUID strings, all timestamps RFC3339, `content`/`data`/
 * `payload` stay `unknown` JSON. */

export type RunStatus =
  | "queued"
  | "running"
  | "executing"
  | "awaiting_approval"
  | "completed"
  | "failed"
  | "cancelled";

export type RunMode = "ask" | "analyze" | "act";

export interface CopilotConversation {
  id: string;
  owner_user_id: string;
  title: string | null;
  status: string;
  summary: string | null;
  archived_at: string | null;
  created_at: string;
  updated_at: string;
}

export interface CopilotMessage {
  id: string;
  conversation_id: string;
  run_id: string | null;
  role: string;
  content: unknown;
  context_refs: unknown;
  attachment_ids: unknown;
  model_id: string | null;
  created_at: string;
}

export interface CopilotRun {
  id: string;
  conversation_id: string;
  status: RunStatus;
  mode: RunMode;
  provider_id: string | null;
  model_id: string | null;
  last_sequence: number;
  step_budget: number;
  tool_call_budget: number;
  token_budget: number | null;
  tokens_used: number;
  steps_used: number;
  deadline: string | null;
  error: unknown;
  idempotency_key: string | null;
  proposed_by_user_id: string;
  cancellation_requested_at: string | null;
  started_at: string;
  finished_at: string | null;
  updated_at: string;
}

/** One SSE/durable event — `sequence` is the dedupe + reconnect cursor. */
export interface CopilotRunEvent {
  run_id?: string;
  sequence: number;
  event_type: string;
  data: unknown;
  created_at?: string;
}

export interface CopilotWriteProposal {
  id: string;
  run_id: string;
  tool_call_id: string;
  tool: string;
  payload: unknown;
  target: unknown;
  status: string;
  proposed_by_user_id: string;
  resolved_by_user_id: string | null;
  resolved_at: string | null;
  expires_at: string | null;
  execution_audit_id: string | null;
  execution_id: string | null;
  created_at: string;
  updated_at: string;
}

export interface CopilotModel {
  provider_id: string;
  model_id: string;
  tools: boolean;
  structured_output: boolean;
  vision: boolean;
  available: boolean;
  auto_default: boolean;
}

export interface CopilotModels {
  models: CopilotModel[];
  auto: CopilotModel | null;
}

export interface CopilotCapabilities {
  domains: Array<{ domain: string; version: string; tools: string[] }>;
}

/** Cursor for `GET /conversations` — keyset on (updated_at, id). */
export interface ConversationCursor {
  updated_at: string;
  id: string;
}

export interface ConversationsPage {
  conversations: CopilotConversation[];
  next_cursor: ConversationCursor | null;
}

export interface ConversationDetail {
  conversation: CopilotConversation;
  /** Oldest → newest (server reverses the bounded DESC read). */
  messages: CopilotMessage[];
}

/** A grounding reference — validated and persisted for audit; NOT yet
 * resolved into model context (server-side follow-up). */
export interface ContextRef {
  kind: string;
  id: string;
  label?: string;
}

export interface StartRunBody {
  message: string;
  mode?: RunMode;
  model_id?: string;
  context_refs?: ContextRef[];
  attachment_ids?: string[];
  /** Client-generated — retries of the same submission dedupe server-side. */
  idempotency_key?: string;
  step_budget?: number;
  tool_call_budget?: number;
  token_budget?: number;
}

/** `POST /runs/{id}/cancel` — 200 cancelled, or 409 `write_in_progress`
 * when an approved write is mid-dispatch (cancel recorded, honored at settle). */
export interface CancelRunResult {
  run: CopilotRun;
  writeInProgress: boolean;
}

export const copilotApi = {
  conversationsPage: (
    params: { cursor?: ConversationCursor; limit?: number } & CallOptions = {},
  ) => {
    const query = new URLSearchParams();
    if (params.limit) query.set("limit", String(params.limit));
    if (params.cursor) {
      query.set("before_updated_at", params.cursor.updated_at);
      query.set("before_id", params.cursor.id);
    }
    const suffix = query.size ? `?${query.toString()}` : "";
    return requestJson<ConversationsPage>(`/api/v1/copilot/conversations${suffix}`, {}, params);
  },
  createConversation: (title?: string, options: CallOptions = {}) =>
    requestJson<{ conversation: CopilotConversation }>(
      "/api/v1/copilot/conversations",
      { method: "POST", body: JSON.stringify({ title }) },
      options,
    ),
  conversation: (id: string, options: CallOptions = {}) =>
    requestJson<ConversationDetail>(
      `/api/v1/copilot/conversations/${encodeURIComponent(id)}`,
      {},
      options,
    ),
  /** 202 Accepted — `{run}`; the run progresses asynchronously via events. */
  startRun: (conversationId: string, body: StartRunBody, options: CallOptions = {}) =>
    requestJson<{ run: CopilotRun }>(
      `/api/v1/copilot/conversations/${encodeURIComponent(conversationId)}/runs`,
      { method: "POST", body: JSON.stringify(body) },
      options,
    ),
  run: (id: string, options: CallOptions = {}) =>
    requestJson<{ run: CopilotRun }>(`/api/v1/copilot/runs/${encodeURIComponent(id)}`, {}, options),
  /** Cancel a queued/running/awaiting run. A 409 `write_in_progress` body
   * still carries the run — mapped to `writeInProgress: true`. */
  cancelRun: async (id: string, options: CallOptions = {}): Promise<CancelRunResult> => {
    const { response, release } = await apiFetch(
      `/api/v1/copilot/runs/${encodeURIComponent(id)}/cancel`,
      { method: "POST" },
      { ...options, allowStatuses: [409] },
    );
    try {
      // 409 carries two different outcomes: `write_in_progress` (payload has
      // a VALID run — surfaced, not thrown) vs already-terminal (a real
      // conflict error). Discriminate on the body's error code, and never
      // fabricate a CopilotRun from a missing/malformed payload.
      const body = (await response.json().catch(() => null)) as {
        run?: unknown;
        error?: string;
      } | null;
      const run =
        body && typeof body.run === "object" && body.run !== null
          ? (body.run as Partial<CopilotRun>)
          : null;
      const runValid = run !== null && typeof run.id === "string" && typeof run.status === "string";
      if (response.status === 409 && body?.error === "write_in_progress" && runValid) {
        return { run: run as CopilotRun, writeInProgress: true };
      }
      if (response.ok && runValid) return { run: run as CopilotRun, writeInProgress: false };
      throw new ApiError(
        response.status,
        errorKind(response.status),
        typeof body?.error === "string" ? body.error : `cancel failed (${response.status})`,
      );
    } finally {
      release();
    }
  },
  /** Approve a staged write proposal — CAS'd server-side; 409 = stale. */
  approveProposal: (id: string, options: CallOptions = {}) =>
    requestJson<{ run_id: string }>(
      `/api/v1/copilot/proposals/${encodeURIComponent(id)}/approve`,
      { method: "POST" },
      options,
    ),
  rejectProposal: (id: string, options: CallOptions = {}) =>
    requestJson<{ run_id: string }>(
      `/api/v1/copilot/proposals/${encodeURIComponent(id)}/reject`,
      { method: "POST" },
      options,
    ),
  models: (options: CallOptions = {}) =>
    requestJson<CopilotModels>("/api/v1/copilot/models", {}, options),
  capabilities: (options: CallOptions = {}) =>
    requestJson<CopilotCapabilities>("/api/v1/copilot/capabilities", {}, options),
};

export { ApiError };

/** Terminal SSE event types — after one of these the run is done and the
 * stream must NOT reconnect (the server also ends the stream, but a proxy
 * drop is indistinguishable, so the client terminates on the verified
 * terminal event rather than on connection close). */
export const TERMINAL_RUN_EVENTS = new Set(["run.completed", "run.failed", "run.cancelled"]);

export function isTerminalRunEvent(eventType: string): boolean {
  return TERMINAL_RUN_EVENTS.has(eventType);
}
