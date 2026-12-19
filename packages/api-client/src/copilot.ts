import { apiFetch, requestJson } from "./http";
import type { CallOptions } from "./http";
import { ApiError, errorKind } from "./errors";
import { TRIGGER_RUN_WINDOW_DAYS } from "./copilot-triggers";
import { PERMISSION_TEXT } from "./surface-words";
import type {
  AiCredits,
  CancelRunResult,
  ConversationCursor,
  ConversationDetail,
  ConversationsPage,
  CopilotCapabilities,
  CopilotConversation,
  CopilotModels,
  CopilotRun,
  FeedbackRating,
  MessageFeedbackResult,
  StartRunBody,
  TriggerRun,
  TriggerRunsQuery,
} from "./copilot-types";
import { INSUFFICIENT_CREDITS } from "./copilot-types";

/** The gate's verdict for an accepted suggestion. */
interface SuggestionGateResult {
  submitted?: boolean;
  authorization_denied?: boolean;
  status?: { success?: boolean; error_details?: string | null } | null;
}

/** Whether a failed request was a refusal for lack of AI credits: HTTP 402, or
 * the `INSUFFICIENT_CREDITS` code in whichever envelope the server used. */
export function isInsufficientCredits(error: unknown): boolean {
  if (!(error instanceof ApiError)) return false;
  return (
    error.status === 402 ||
    error.code === INSUFFICIENT_CREDITS ||
    error.message.includes(INSUFFICIENT_CREDITS)
  );
}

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
    return requestJson<ConversationsPage>(
      `/api/v1/copilot/conversations${suffix}`,
      {},
      params,
    );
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
  startRun: (
    conversationId: string,
    body: StartRunBody,
    options: CallOptions = {},
  ) =>
    requestJson<{ run: CopilotRun }>(
      `/api/v1/copilot/conversations/${encodeURIComponent(conversationId)}/runs`,
      { method: "POST", body: JSON.stringify(body) },
      options,
    ),
  /** The caller's own automatic runs (started by a trigger, acting for them),
   * newest first. Owner-scoped server-side; chat runs are never listed. */
  triggerRuns: (query: TriggerRunsQuery = {}, options: CallOptions = {}) => {
    const params = new URLSearchParams();
    if (query.status) params.set("status", query.status);
    if (query.proposalStatus)
      params.set("proposal_status", query.proposalStatus);
    if (query.since) params.set("since", query.since);
    if (query.limit) params.set("limit", String(query.limit));
    const suffix = params.size ? `?${params.toString()}` : "";
    return requestJson<{ trigger_runs: TriggerRun[] }>(
      `/api/v1/copilot/trigger-runs${suffix}`,
      {},
      options,
    );
  },
  /** The caller's automatic runs that need a person: drafts waiting for review,
   * tasks that failed and drafts that lapsed unreviewed. The last two are
   * limited to the recent past (`TRIGGER_RUN_WINDOW_DAYS`). */
  triggerRunsNeedingAttention: async (
    options: CallOptions = {},
    now: number = Date.now(),
  ): Promise<TriggerRun[]> => {
    const since = new Date(
      now - TRIGGER_RUN_WINDOW_DAYS * 24 * 60 * 60 * 1000,
    ).toISOString();
    const [awaiting, failed, expired] = await Promise.all([
      copilotApi.triggerRuns(
        { status: "awaiting_approval", limit: 50 },
        options,
      ),
      copilotApi.triggerRuns({ status: "failed", since, limit: 50 }, options),
      copilotApi.triggerRuns(
        { status: "completed", proposalStatus: "expired", since, limit: 50 },
        options,
      ),
    ]);
    return [
      ...awaiting.trigger_runs,
      ...failed.trigger_runs,
      ...expired.trigger_runs,
    ];
  },
  run: (id: string, options: CallOptions = {}) =>
    requestJson<{ run: CopilotRun }>(
      `/api/v1/copilot/runs/${encodeURIComponent(id)}`,
      {},
      options,
    ),
  /** Cancel a queued/running/awaiting run. A 409 `write_in_progress` body
   * still carries the run — mapped to `writeInProgress: true`. */
  cancelRun: async (
    id: string,
    options: CallOptions = {},
  ): Promise<CancelRunResult> => {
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
      const runValid =
        run !== null &&
        typeof run.id === "string" &&
        typeof run.status === "string";
      if (
        response.status === 409 &&
        body?.error === "write_in_progress" &&
        runValid
      ) {
        return { run: run as CopilotRun, writeInProgress: true };
      }
      if (response.ok && runValid)
        return { run: run as CopilotRun, writeInProgress: false };
      throw new ApiError(
        response.status,
        errorKind(response.status),
        typeof body?.error === "string"
          ? body.error
          : `cancel failed (${response.status})`,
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
  /** `POST /api/v1/copilot/suggestions/{id}/accept`. HTTP 200 does not mean the
   * entry was posted: the gate can answer denied or not submitted, and then this
   * throws the reason in words. */
  acceptSuggestion: async (
    id: string,
    options: CallOptions = {},
  ): Promise<void> => {
    const result = await requestJson<SuggestionGateResult>(
      `/api/v1/copilot/suggestions/${encodeURIComponent(id)}/accept`,
      { method: "POST" },
      options,
    );
    if (result.authorization_denied) throw new Error(PERMISSION_TEXT);
    if (!result.submitted || result.status?.success === false) {
      throw new Error(
        result.status?.error_details?.trim() ||
          "The entry was not posted. Nothing was changed in your books.",
      );
    }
  },
  /** Rate an assistant message (the caller's own rating; a repeat replaces it). */
  setMessageFeedback: (
    messageId: string,
    rating: FeedbackRating,
    comment?: string,
    options: CallOptions = {},
  ) =>
    requestJson<MessageFeedbackResult>(
      `/api/v1/copilot/messages/${encodeURIComponent(messageId)}/feedback`,
      {
        method: "PUT",
        body: JSON.stringify(comment ? { rating, comment } : { rating }),
      },
      options,
    ),
  clearMessageFeedback: (messageId: string, options: CallOptions = {}) =>
    requestJson<MessageFeedbackResult>(
      `/api/v1/copilot/messages/${encodeURIComponent(messageId)}/feedback`,
      { method: "DELETE" },
      options,
    ),
  /** Run the answer again. Only the last answer of a conversation may be
   * retried; the new run is returned like a started one. */
  retryRun: (runId: string, options: CallOptions = {}) =>
    requestJson<{ run: CopilotRun }>(
      `/api/v1/copilot/runs/${encodeURIComponent(runId)}/retry`,
      { method: "POST" },
      options,
    ),
  /** The workspace's AI credit balance and its newest ledger rows. */
  credits: (limit = 20, options: CallOptions = {}) =>
    requestJson<AiCredits>(
      `/api/v1/copilot/credits?limit=${encodeURIComponent(String(limit))}`,
      {},
      options,
    ),
  /** The link to buy credits or a plan, from the hosted service's billing
   * service. Not available on a local runtime. */
  checkoutLink: (product: string, options: CallOptions = {}) =>
    requestJson<{ url: string }>(
      `/api/v2/billing/checkout-link?product=${encodeURIComponent(product)}`,
      {},
      options,
    ),
  models: (options: CallOptions = {}) =>
    requestJson<CopilotModels>("/api/v1/copilot/models", {}, options),
  capabilities: (options: CallOptions = {}) =>
    requestJson<CopilotCapabilities>(
      "/api/v1/copilot/capabilities",
      {},
      options,
    ),
};
