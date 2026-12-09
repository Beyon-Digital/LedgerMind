// What goes back to the server for one tool call is bounded, so one huge
// answer can never swell the conversation the model re-reads on every step.

/** Above this many characters of JSON a result is replaced by its start. */
export const MAX_RESULT_CHARS = 192 * 1024;
const PARTIAL_CHARS = 64 * 1024;

export function capResult(result: unknown): unknown {
  const json = JSON.stringify(result ?? null) ?? "null";
  if (json.length <= MAX_RESULT_CHARS) return result;
  return {
    truncated: true,
    original_chars: json.length,
    note: "This result was too large to send whole; only its start is shown. Ask for less: a smaller page, or a narrower command.",
    partial: json.slice(0, PARTIAL_CHARS),
  };
}
