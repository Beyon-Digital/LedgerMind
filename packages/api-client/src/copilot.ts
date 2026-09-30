import { apiFetch, requestJson } from "./http";
import type { CallOptions } from "./http";
import { ApiError, errorKind } from "./errors";
import type {
  CancelRunResult,
  ConversationCursor,
  ConversationDetail,
  ConversationsPage,
  CopilotCapabilities,
  CopilotConversation,
  CopilotModels,
  CopilotRun,
  StartRunBody,
} from "./copilot-types";

/** Typed client for the durable Copilot REST surface
 * (`/api/v1/copilot/conversations|runs|proposals|models|capabilities`). */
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
