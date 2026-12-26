/** What a failed Copilot run tells the person, from the run's error.
 *
 * The server's message is written for people only for the codes in
 * `SAYS_ITSELF`. Elsewhere it is internal detail (a provider's address, a
 * stack of causes), so the code picks a plain sentence instead. */
const SAYS_ITSELF = new Set([
  "model_not_configured",
  "insufficient_credits",
  // The call could not be recorded, or was stopped before or after the model.
  "ai_record_unavailable",
  "ai_blocked",
  "ai_content_blocked",
  "ai_check_unavailable",
]);

const BY_CODE: Record<string, string> = {
  provider_unavailable: "The AI service couldn't be reached. Try again.",
  provider_timeout: "The AI service took too long to answer. Try again.",
  deadline_exceeded: "It took too long to finish. Try again.",
  invalid_model_response: "The AI's answer couldn't be read. Try again.",
  budget_exceeded:
    "This needed more than one request allows. Try asking for less.",
  tool_denied: "That action isn't allowed for you here.",
  interrupted: "It was interrupted before finishing. Try again.",
  stale_proposal: "The records changed while it waited. Ask again.",
  proposal_expired: "The approval ran out of time. Ask again.",
  // The change may or may not have happened: never say it did not.
  execution_unknown:
    "We couldn't confirm whether the change was made. Check before trying again.",
  write_in_progress:
    "The change was already being made. Check before trying again.",
  trigger_owner_unauthorized: "The person this runs for no longer has access.",
  trigger_tenant_unsupported:
    "Automatic runs aren't available for this workspace.",
};

export function runErrorText(error: unknown): string {
  if (error && typeof error === "object") {
    const { code, message } = error as { code?: unknown; message?: unknown };
    if (typeof code === "string" && code) {
      if (SAYS_ITSELF.has(code) && typeof message === "string" && message)
        return message;
      return BY_CODE[code] ?? "Something went wrong. Try again.";
    }
  }
  return "Something went wrong. Try again.";
}
