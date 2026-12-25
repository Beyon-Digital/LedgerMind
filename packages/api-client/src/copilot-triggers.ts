import type { TriggerKind, TriggerRun } from "./copilot-types";

/** The words for what started an automatic run, as they complete
 * "Started automatically: ...". */
const KIND_WORDS: Record<TriggerKind, string> = {
  DOCUMENT_REGISTERED: "supplier bill uploaded",
  BANK_IMPORT_COMMITTED: "bank import",
  DAILY_SWEEP: "daily review",
  TAX_RETURN_PREP: "GST return",
};

export function triggerKindWords(
  kind: string | null | undefined,
): string | null {
  return kind && Object.prototype.hasOwnProperty.call(KIND_WORDS, kind)
    ? KIND_WORDS[kind as TriggerKind]
    : null;
}

/** "Started automatically: supplier bill uploaded". A kind this client does not
 * know still reads as automatic, without a reason. */
export function triggerStartedText(kind: string | null | undefined): string {
  const words = triggerKindWords(kind);
  return words ? `Started automatically: ${words}` : "Started automatically";
}

/** What a conversation message's content says when the platform, not a person,
 * wrote it. `null` for every other message (a person's words, an answer, a tool
 * result): the stored text of a trigger message is the fixed instruction the run
 * starts from, which nobody typed and a person should not read as their own. */
export function triggerMessageText(content: unknown): string | null {
  if (!content || typeof content !== "object") return null;
  const record = content as Record<string, unknown>;
  if (record["type"] !== "trigger") return null;
  return triggerStartedText(
    typeof record["kind"] === "string" ? record["kind"] : null,
  );
}

const FAILURE_WORDS: Record<string, string> = {
  provider_unavailable: "The AI service could not be reached.",
  provider_timeout: "The AI service took too long to answer.",
  model_not_configured: "No AI model is set up for this workspace.",
  invalid_model_response: "The AI gave an answer that could not be used.",
  ai_record_unavailable:
    "The AI call could not be recorded, so it was not made.",
  ai_blocked: "AI has been turned off for the person this runs as.",
  ai_content_blocked: "A content check stopped the AI call.",
  ai_check_unavailable:
    "Content could not be checked, so the AI call was not made.",
  budget_exceeded: "The task used up its allowance before it finished.",
  deadline_exceeded: "The task took too long and was stopped.",
  interrupted: "The task was interrupted before it finished.",
  trigger_owner_unauthorized:
    "The person who turned this on no longer has access.",
  trigger_tenant_unsupported:
    "Automatic tasks are not available for this workspace.",
  execution_unknown:
    "An approved change could not be confirmed. Check the records before you try again.",
  stale_proposal: "The draft was out of date by the time it was reviewed.",
};

/** A failed run's error code in plain words. Anything unrecognised reads as a
 * general fault, never as the raw code. The general words make no claim about
 * the books: a run can fail on a later turn, after an approved change was
 * already applied, so only the conversation can say what finished. */
export function triggerFailureWords(code: string | null | undefined): string {
  return (
    (code && Object.prototype.hasOwnProperty.call(FAILURE_WORDS, code)
      ? FAILURE_WORDS[code]
      : undefined) ??
    "Something went wrong. Open the conversation to see what finished before you try again."
  );
}

/** How far back a failed or lapsed automatic run stays in the Tasks list. A run
 * that waits for review is always listed, because it expires on its own. */
export const TRIGGER_RUN_WINDOW_DAYS = 7;

/** What an automatic run needs from a person.
 * - `awaiting`: it drafted a change that waits for review.
 * - `failed`: it stopped with an error.
 * - `expired`: its draft lapsed before anyone reviewed it. */
export type TriggerRunAttention = "awaiting" | "failed" | "expired";

export const TRIGGER_RUN_TITLE: Record<TriggerRunAttention, string> = {
  awaiting: "Review what the AI drafted",
  failed: "An automatic AI task failed",
  expired: "An AI draft expired unreviewed",
};

/** Whether (and why) an automatic run is something a person should look at.
 * A run that finished with nothing to decide, is still working or was
 * cancelled is `null`: it is not a task. */
export function triggerRunAttention(
  run: TriggerRun,
): TriggerRunAttention | null {
  const proposal = run.proposal;
  if (run.status === "awaiting_approval" && proposal?.status === "pending")
    return "awaiting";
  if (run.status === "failed") return "failed";
  if (run.status === "completed" && proposal?.status === "expired")
    return "expired";
  return null;
}
