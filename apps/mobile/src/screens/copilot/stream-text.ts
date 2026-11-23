import type { CopilotRunEvent } from "../../lib/copilot-api";

/** `CopilotMessage.content` is `unknown` JSON on the wire — extract the
 * human-readable text defensively. */
export function messageText(content: unknown): string {
  if (typeof content === "string") return content;
  if (content && typeof content === "object") {
    const record = content as Record<string, unknown>;
    for (const key of ["text", "body", "content", "message"]) {
      const value = record[key];
      if (typeof value === "string") return value;
    }
  }
  return "";
}

/** The model turn a streamed delta belongs to. Events written before turns
 * existed carry none, which counts as turn 0. */
function deltaTurn(event: CopilotRunEvent): number {
  const turn = (event.data as Record<string, unknown> | undefined)?.turn;
  return typeof turn === "number" && Number.isFinite(turn) ? turn : 0;
}

/** Text streamed so far for the live answer: the deltas of the highest turn
 * seen. A turn that ends in a tool call streams text that is never saved as
 * an answer, so once a later turn starts, the earlier turn's text drops. */
export function streamedText(events: CopilotRunEvent[]): string {
  const deltas = events.filter((e) => /delta|token/i.test(e.event_type));
  const latest = deltas.reduce((turn, e) => Math.max(turn, deltaTurn(e)), 0);
  return deltas
    .filter((e) => deltaTurn(e) === latest)
    .map((e) =>
      messageText(
        (e.data as Record<string, unknown> | undefined)?.delta ?? e.data,
      ),
    )
    .join("");
}
