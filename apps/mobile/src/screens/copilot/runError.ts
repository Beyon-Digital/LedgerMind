/** What a failed run tells the person. The server's message is shown as it
 * is, because it already names where to act (for example where to set an AI
 * provider); a run that carries only a code shows the code. */
export function runErrorText(error: unknown): string {
  if (error && typeof error === "object") {
    const e = error as Record<string, unknown>;
    if (typeof e.message === "string" && e.message) return e.message;
    if (typeof e.code === "string" && e.code) return e.code;
  }
  return "The run failed before finishing.";
}
