/** Durable Copilot wire shapes — mirrors apps/core/src/copilot/conversations/types.rs. */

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
  /** AI credits the run used, a decimal string. Absent or null until known, and
   * on servers that do not meter credits. */
  credits_charged?: string | null;
  /** The person's message the run answered. Servers name it `message_id` or
   * `user_message_id`; older ones send neither. */
  message_id?: string | null;
  user_message_id?: string | null;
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
  /** Whether the provider accepts documents (PDFs) directly. Older servers omit it. */
  documents?: boolean;
  streaming?: boolean;
  /** Longest answer one call may produce. Older servers omit it. */
  max_output_tokens?: number;
  context_window?: number | null;
  available: boolean;
  auto_default: boolean;
  /** How many credits one unit of use costs on this model, relative to the
   * standard rate (a decimal string). Absent on servers that do not meter. */
  credit_multiplier?: string | null;
  input_credits_per_1k?: string | null;
  output_credits_per_1k?: string | null;
}

export interface CopilotModels {
  models: CopilotModel[];
  auto: CopilotModel | null;
}

export interface CopilotCapabilities {
  domains: Array<{ domain: string; version: string; tools: string[] }>;
  /** Whether the workspace's document trigger takes a document added from the
   * composer, so it is already with Copilot and the composer starts no run for
   * it. `null` when that cannot be established. */
  document_trigger_active?: boolean | null;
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

/** One write Copilot proposed in a conversation, and how it stands. */
export interface CopilotProposal {
  id: string;
  run_id: string;
  tool_call_id: string;
  tool: string;
  /** `pending`, `approved`, `rejected`, `executing`, `executed`, `stale`,
   * `expired`, `failed` or `execution_unknown`. */
  status: string;
  /** The readable change it was parked with; parse it with `readableView`.
   * Absent on a proposal parked before previews were kept for every write. */
  preview: unknown;
  resolved_at: string | null;
  expires_at: string | null;
  created_at: string;
}

export type FeedbackRating = "up" | "down";

/** The caller's own rating of one assistant message. */
export interface MessageFeedback {
  rating: FeedbackRating;
  comment: string | null;
}

/** `PUT|DELETE /messages/{id}/feedback`. A cleared rating is `null`. */
export interface MessageFeedbackResult {
  message_id: string;
  rating: FeedbackRating | null;
  comment: string | null;
}

/** The longest comment a rating may carry. */
export const FEEDBACK_COMMENT_MAX = 1000;

export interface ConversationDetail {
  conversation: CopilotConversation;
  /** Oldest → newest (server reverses the bounded DESC read). */
  messages: CopilotMessage[];
  /** The conversation's write proposals, oldest first. Older servers send none. */
  proposals?: CopilotProposal[];
  /** The caller's ratings, by assistant message id. Older servers send none. */
  feedback?: Record<string, MessageFeedback>;
}

export type AiCreditKind = "GRANT" | "DEBIT" | "REFUND" | "ADJUST" | "SIGNUP";

/** One row of the AI credit ledger. Amounts are decimal strings; a debit is negative. */
export interface AiCreditEntry {
  id: string;
  at: string;
  kind: AiCreditKind;
  amount: string;
  balance_after: string;
  run_id: string | null;
  conversation_id: string | null;
  purpose: string | null;
  model_id: string | null;
  prompt_tokens: number | null;
  completion_tokens: number | null;
  priced: boolean;
  memo: string | null;
}

/** `GET /api/v1/copilot/credits`. */
export interface AiCredits {
  /** The workspace's balance, a decimal string. */
  balance: string;
  unit: string;
  /** Whether a run is refused when the balance is empty. */
  enforced: boolean;
  /** Newest first. */
  recent: AiCreditEntry[];
  next_cursor: string | null;
}

/** The error code a server sends with HTTP 402 when a run cannot start for lack of credits. */
export const INSUFFICIENT_CREDITS = "INSUFFICIENT_CREDITS";

/** A grounding reference. Refs of a resolvable kind (`invoice`, `bill`, `party`,
 * `item`, `bank_line`, `gst_return`, `ai_action`) are validated before the run
 * starts and shown to the model as quoted record data; refs of any other kind
 * are stored for audit only. A `gst_return` id is `YYYY-MM` with an optional
 * `:GSTIN`; every other id is the record's id. */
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
  /** The agent profile the run executes under (act mode only), for example
   * `agent.ap_specialist`, which lets a run draft a bill from a document. */
  profile?: string;
}

/** `POST /runs/{id}/cancel` — 200 cancelled, or 409 `write_in_progress`
 * when an approved write is mid-dispatch (cancel recorded, honored at settle). */
export interface CancelRunResult {
  run: CopilotRun;
  writeInProgress: boolean;
}

/** Terminal SSE event types — after one of these the run is done and the
 * stream must NOT reconnect. */
export const TERMINAL_RUN_EVENTS = new Set([
  "run.completed",
  "run.failed",
  "run.cancelled",
]);

export function isTerminalRunEvent(eventType: string): boolean {
  return TERMINAL_RUN_EVENTS.has(eventType);
}

/** What started an automatic run — mirrors `TriggerKind` in
 * `apps/core/src/copilot/conversations/types.rs`. */
export type TriggerKind =
  | "DOCUMENT_REGISTERED"
  | "BANK_IMPORT_COMMITTED"
  | "DAILY_SWEEP"
  | "TAX_RETURN_PREP";

/** The states an automatic run is listed in (`GET /copilot/trigger-runs?status=`). */
export type TriggerRunStatus = "awaiting_approval" | "failed" | "completed";

/** A run's newest write proposal, as the review list shows it. */
export interface TriggerRunProposal {
  id: string;
  /** `pending`, `approved`, `rejected`, `expired`, ... */
  status: string;
  /** The readable headline of what the AI drafted; null when the write has none. */
  headline: string | null;
  expires_at: string | null;
}

/** One automatic run of the caller's own. Never carries model text beyond the
 * proposal headline, and a failed run carries its error code, not its message. */
export interface TriggerRun {
  run_id: string;
  conversation_id: string;
  kind: TriggerKind;
  /** The ids the trigger pinned (for example `{date}` for the daily review). */
  subject?: Record<string, unknown>;
  status: RunStatus;
  created_at: string;
  updated_at: string;
  error_code: string | null;
  proposal: TriggerRunProposal | null;
}

export interface TriggerRunsQuery {
  status?: TriggerRunStatus;
  /** Only runs whose newest proposal is in this status. */
  proposalStatus?: string;
  /** RFC 3339: only runs that last changed at or after it. */
  since?: string;
  limit?: number;
}
