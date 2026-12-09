/**
 * A failed test carries the provider's raw reply, usually a status line followed by JSON.
 * Show the provider's own sentence and the status; anything else is shown as received.
 */
export function providerMessage(detail: string): string {
  const start = detail.indexOf("{");
  if (start < 0) return detail;
  try {
    const body = JSON.parse(detail.slice(start)) as {
      message?: unknown;
      error?: { message?: unknown };
    };
    const message = body.error?.message ?? body.message;
    if (typeof message !== "string" || !message.trim()) return detail;
    const status = /status code (\d{3})/.exec(detail.slice(0, start))?.[1];
    return status ? `${message} (${status})` : message;
  } catch {
    return detail;
  }
}
