import { ApiError } from "./errors";
import { apiFetch } from "./http";
import { isTerminalRunEvent, type CopilotRunEvent } from "./copilot-types";

/** Parsed SSE frame from `GET /api/v1/copilot/runs/{id}/events?stream=sse`.
 * `id:` carries the durable sequence used for Last-Event-ID reconnects. */
interface SseFrame {
  id: string | null;
  event: string | null;
  data: string;
}

/** Split a byte stream into SSE frames (blank-line delimited; `data:` lines
 * join with \n per the spec). Buffer-safe across arbitrary chunk edges. */
export class SseFrameParser {
  private buffer = "";
  private decoder = new TextDecoder();

  /** Feed a chunk; returns all complete frames now available. */
  push(chunk: Uint8Array): SseFrame[] {
    this.buffer += this.decoder.decode(chunk, { stream: true });
    const frames: SseFrame[] = [];
    let idx: number;
    // SSE frames are delimited by a blank line (\n\n or \r\n\r\n).
    while ((idx = this.buffer.search(/\r?\n\r?\n/)) !== -1) {
      const raw = this.buffer.slice(0, idx);
      const sep = this.buffer.slice(idx).match(/^\r?\n\r?\n/)![0];
      this.buffer = this.buffer.slice(idx + sep.length);
      const frame = SseFrameParser.parse(raw);
      if (frame) frames.push(frame);
    }
    return frames;
  }

  /** Flush any trailing complete frame at stream end. */
  flush(): SseFrame[] {
    const tail = this.decoder.decode();
    this.buffer += tail;
    const raw = this.buffer;
    this.buffer = "";
    const frame = SseFrameParser.parse(raw);
    return frame ? [frame] : [];
  }

  private static parse(raw: string): SseFrame | null {
    if (!raw.trim()) return null;
    let id: string | null = null;
    let event: string | null = null;
    const data: string[] = [];
    for (const line of raw.split(/\r?\n/)) {
      if (!line || line.startsWith(":")) continue; // comment/keepalive
      const colon = line.indexOf(":");
      const field = colon === -1 ? line : line.slice(0, colon);
      let value = colon === -1 ? "" : line.slice(colon + 1);
      if (value.startsWith(" ")) value = value.slice(1);
      switch (field) {
        case "id":
          id = value;
          break;
        case "event":
          event = value;
          break;
        case "data":
          data.push(value);
          break;
        default:
          break; // unknown field — ignore per spec
      }
    }
    if (event === null && data.length === 0) return null;
    return { id, event, data: data.join("\n") };
  }
}

export interface RunEventHandlers {
  onEvent: (event: CopilotRunEvent) => void;
  /** Fires once the VERIFIED terminal event (run.completed/failed/cancelled)
   * has been delivered — the subscription resolves right after. */
  onTerminal?: (event: CopilotRunEvent) => void;
  onError?: (error: unknown) => void;
}

const RECONNECT_BASE_MS = 500;
const RECONNECT_MAX_MS = 5_000;

/** Failure classes that mean "try again": transient network drops, dead
 * stream reads, and the proxy/server overload statuses. Everything else —
 * 401/403 (auth), 404 (unknown run), 4xx contract errors, other 5xx — is
 * terminal for this subscription and surfaces via `onError`. */
function isRetryableStreamFailure(error: unknown): boolean {
  if (error instanceof ApiError) {
    const status: number = error.status;
    return error.kind === "network" || status === 502 || status === 503 || status === 504;
  }
  // Raw fetch() TypeError, ReadableStream read failures, missing body —
  // all transient transport faults.
  return true;
}

const sleep = (ms: number, signal: AbortSignal) =>
  new Promise<void>((resolve, reject) => {
    if (signal.aborted) return reject(signal.reason ?? new DOMException("Aborted", "AbortError"));
    const t = setTimeout(resolve, ms);
    signal.addEventListener(
      "abort",
      () => {
        clearTimeout(t);
        reject(signal.reason ?? new DOMException("Aborted", "AbortError"));
      },
      { once: true },
    );
  });

/** Subscribe to a run's durable event stream.
 *
 * Contract (brief §S):
 * - events dedupe by `sequence` — replays and live fanout overlap freely;
 * - on a dropped stream WITHOUT a terminal event, reconnect with
 *   `after_sequence`/`Last-Event-ID` set to the last delivered sequence —
 *   the server replays strictly after it, so no event is lost or applied
 *   twice;
 * - a verified terminal event ends the subscription (never a proxy close);
 * - transient failures — dropped stream, fetch()/reader exceptions, and
 *   502/503/504 — reconnect with bounded exponential backoff; permanent
 *   failures (401/403/404/other statuses) surface via `onError` and end it;
 * - aborting `signal` (hook cleanup AND workspace switch — the internal
 *   controller joins both) stops everything; frames arriving after an abort
 *   are dropped, so a tenant-A event can never land on tenant-B.
 */
export async function subscribeRunEvents(
  runId: string,
  handlers: RunEventHandlers,
  signal: AbortSignal,
  afterSequence = 0,
): Promise<void> {
  let lastSequence = afterSequence;
  let attempt = 0;

  const dispatch = (frame: SseFrame): boolean => {
    const sequence = frame.id ? Number(frame.id) : NaN;
    const eventType = frame.event ?? "message";
    let data: unknown = null;
    try {
      data = frame.data ? JSON.parse(frame.data) : null;
    } catch {
      return false; // malformed payload frame — skip, keep streaming
    }
    if (!Number.isFinite(sequence)) return false;
    if (sequence <= lastSequence) return false; // replay/live overlap — dedupe
    lastSequence = sequence;
    const event: CopilotRunEvent = { sequence, event_type: eventType, data };
    if (signal.aborted) return true; // post-switch frame — drop everything
    handlers.onEvent(event);
    if (isTerminalRunEvent(eventType)) {
      handlers.onTerminal?.(event);
      return true;
    }
    return false;
  };

  while (!signal.aborted) {
    const query = lastSequence > 0 ? `&after_sequence=${lastSequence}` : "";
    const sequenceAtOpen = lastSequence;
    let release = () => {};
    try {
      const stream = await apiFetch(
        `/api/v1/copilot/runs/${encodeURIComponent(runId)}/events?stream=sse${query}`,
        // Last-Event-ID is the reconnect contract the server prefers.
        { headers: { accept: "text/event-stream", "last-event-id": String(lastSequence) } },
        { signal },
      );
      release = stream.release;
      const body = stream.response.body;
      if (!body) throw new Error("SSE response had no body");
      const reader = body.getReader();
      const parser = new SseFrameParser();
      let terminal = false;
      try {
        for (;;) {
          const { done, value } = await reader.read();
          if (done) break;
          for (const frame of parser.push(value)) {
            if (dispatch(frame)) {
              terminal = true;
              break;
            }
          }
          if (terminal) break;
        }
        if (!terminal) {
          for (const frame of parser.flush()) {
            if (dispatch(frame)) {
              terminal = true;
              break;
            }
          }
        }
      } finally {
        reader.cancel().catch(() => undefined);
      }
      release();
      release = () => {};
      if (terminal || signal.aborted) return;
      // Stream closed without a terminal event — proxy drop or server
      // restart. Reconnect from lastSequence; events keep flowing.
      if (lastSequence > sequenceAtOpen) attempt = 0; // healthy link — reset backoff
      attempt += 1;
      await sleep(Math.min(RECONNECT_BASE_MS * 2 ** attempt, RECONNECT_MAX_MS), signal);
    } catch (e) {
      release();
      if (signal.aborted || (e instanceof DOMException && e.name === "AbortError")) return;
      if (!isRetryableStreamFailure(e)) {
        // Permanent failure (auth, unknown run, contract error) — surface
        // it once and end the subscription instead of spinning.
        handlers.onError?.(e);
        return;
      }
      // Transient drop (network exception, dead reader, 502/503/504) —
      // resume from the last durable sequence with bounded backoff.
      if (lastSequence > sequenceAtOpen) attempt = 0;
      attempt += 1;
      try {
        await sleep(Math.min(RECONNECT_BASE_MS * 2 ** attempt, RECONNECT_MAX_MS), signal);
      } catch {
        return; // aborted mid-backoff
      }
    }
  }
}
