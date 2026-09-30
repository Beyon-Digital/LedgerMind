import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { resolveActiveWorkspace } from "./active-workspace";
import { ApiError } from "./accounting-api";
import { copilotApi, isTerminalRunEvent } from "./copilot-api";
import { SseFrameParser, subscribeRunEvents } from "./copilot-events";

const TENANTS = {
  tenant_mappings: [
    { tenant_id: "tenant-a", label: "Alpha" },
    { tenant_id: "tenant-b", label: "Beta" },
  ],
};

const enc = (s: string) => new TextEncoder().encode(s);

function sseFrame(sequence: number, event: string, data: unknown): string {
  return `id: ${sequence}\nevent: ${event}\ndata: ${JSON.stringify(data)}\n\n`;
}

/** A Response whose body streams the given chunks then closes. */
function sseResponse(chunks: string[]): Response {
  const stream = new ReadableStream<Uint8Array>({
    start(controller) {
      for (const c of chunks) controller.enqueue(enc(c));
      controller.close();
    },
  });
  return new Response(stream, { status: 200 });
}

function resolve(tenantId = "tenant-a"): void {
  resolveActiveWorkspace({ ...TENANTS, active_tenant_context: tenantId });
}

describe("SseFrameParser", () => {
  it("parses complete frames split across chunk boundaries", () => {
    const parser = new SseFrameParser();
    const wire = sseFrame(3, "message.delta", { text: "hel" }) + sseFrame(4, "run.started", {});
    // split mid-frame
    const first = parser.push(enc(wire.slice(0, 20)));
    expect(first).toHaveLength(0);
    const rest = [...parser.push(enc(wire.slice(20))), ...parser.flush()];
    expect(rest).toHaveLength(2);
    expect(rest[0]).toEqual({ id: "3", event: "message.delta", data: '{"text":"hel"}' });
    expect(rest[1]?.event).toBe("run.started");
  });

  it("skips keepalive comments and joins multi-line data", () => {
    const parser = new SseFrameParser();
    const frames = parser.push(enc(': keepalive\n\nid: 9\nevent: x\ndata: {"a":\ndata: 1}\n\n'));
    expect(frames).toHaveLength(1);
    expect(frames[0]?.data).toBe('{"a":\n1}');
  });
});

describe("subscribeRunEvents", () => {
  beforeEach(() => {
    localStorage.clear();
    resolve("tenant-a");
  });
  afterEach(() => vi.unstubAllGlobals());

  it("delivers deduped events in order and stops at the terminal event", async () => {
    const wire =
      sseFrame(1, "run.started", {}) +
      sseFrame(2, "message.delta", { t: "a" }) +
      sseFrame(2, "message.delta", { t: "a" }) + // duplicate replay
      sseFrame(3, "run.completed", { ok: true }) +
      sseFrame(4, "message.delta", { t: "after-terminal" }); // must not arrive
    const fetchMock = vi.fn().mockResolvedValue(sseResponse([wire]));
    vi.stubGlobal("fetch", fetchMock);

    const events: Array<[number, string]> = [];
    let terminal: string | undefined;
    await subscribeRunEvents(
      "run-1",
      {
        onEvent: (e) => events.push([e.sequence, e.event_type]),
        onTerminal: (e) => {
          terminal = e.event_type;
        },
      },
      new AbortController().signal,
    );

    expect(events).toEqual([
      [1, "run.started"],
      [2, "message.delta"],
      [3, "run.completed"],
    ]);
    expect(terminal).toBe("run.completed");
    // terminal → no reconnect
    expect(fetchMock).toHaveBeenCalledOnce();
  });

  it("reconnects from the last sequence when the stream drops mid-run", async () => {
    // first connection: two events, no terminal, stream ends (proxy drop)
    const first = sseResponse([sseFrame(1, "run.started", {}) + sseFrame(2, "tool.started", {})]);
    // second connection: replay includes seq 2 (deduped) then completes
    const second = sseResponse([
      sseFrame(2, "tool.started", {}) + sseFrame(3, "run.completed", {}),
    ]);
    const fetchMock = vi.fn().mockResolvedValueOnce(first).mockResolvedValueOnce(second);
    vi.stubGlobal("fetch", fetchMock);

    const events: Array<[number, string]> = [];
    await subscribeRunEvents(
      "run-1",
      { onEvent: (e) => events.push([e.sequence, e.event_type]) },
      new AbortController().signal,
    );

    expect(fetchMock).toHaveBeenCalledTimes(2);
    // reconnect carries Last-Event-ID + after_sequence = 2
    const reconnectInit = fetchMock.mock.calls[1]?.[1] as RequestInit;
    const headers = new Headers(reconnectInit.headers);
    expect(headers.get("last-event-id")).toBe("2");
    expect(String(fetchMock.mock.calls[1]?.[0])).toContain("after_sequence=2");
    // no duplicate delivery across the reconnect boundary
    expect(events).toEqual([
      [1, "run.started"],
      [2, "tool.started"],
      [3, "run.completed"],
    ]);
  });

  it("drops frames arriving after abort — a post-switch event never lands", async () => {
    let innerAbort: AbortSignal | null = null;
    // fetch never resolves on its own; it aborts when the wired signal fires
    const fetchMock = vi.fn().mockImplementation((_url: unknown, init: RequestInit) => {
      innerAbort = init.signal as AbortSignal;
      return new Promise<Response>((_resolve, reject) => {
        init.signal?.addEventListener("abort", () =>
          reject(new DOMException("Aborted", "AbortError")),
        );
      });
    });
    vi.stubGlobal("fetch", fetchMock);

    const controller = new AbortController();
    const events: number[] = [];
    const done = subscribeRunEvents(
      "run-1",
      { onEvent: (e) => events.push(e.sequence) },
      controller.signal,
    );
    // let the subscription open, then kill it (workspace switch / unmount)
    await new Promise((r) => setTimeout(r, 0));
    controller.abort();
    await done;
    expect((innerAbort as AbortSignal | null)?.aborted).toBe(true);
    expect(events).toEqual([]);
  });

  it("reconnects with after_sequence + Last-Event-ID when the reader throws mid-stream", async () => {
    // connection 1: events 1,2,3 then the transport dies (reader throws)
    const dying = new Response(
      new ReadableStream<Uint8Array>({
        start(controller) {
          controller.enqueue(
            enc(
              sseFrame(1, "run.started", {}) +
                sseFrame(2, "message.delta", {}) +
                sseFrame(3, "tool.started", {}),
            ),
          );
          // error AFTER the queued chunk is consumed — reader.read() throws
          setTimeout(() => controller.error(new Error("connection reset")), 0);
        },
      }),
      { status: 200 },
    );
    // connection 2: replays seq 3 (deduped), then 4,5,terminal 6
    const resumed = sseResponse([
      sseFrame(3, "tool.started", {}) +
        sseFrame(4, "tool.completed", {}) +
        sseFrame(5, "message.delta", {}) +
        sseFrame(6, "run.completed", {}),
    ]);
    const fetchMock = vi.fn().mockResolvedValueOnce(dying).mockResolvedValueOnce(resumed);
    vi.stubGlobal("fetch", fetchMock);

    const events: Array<[number, string]> = [];
    await subscribeRunEvents(
      "run-1",
      { onEvent: (e) => events.push([e.sequence, e.event_type]) },
      new AbortController().signal,
    );

    expect(fetchMock).toHaveBeenCalledTimes(2);
    const url = String(fetchMock.mock.calls[1]?.[0]);
    const headers = new Headers((fetchMock.mock.calls[1]?.[1] as RequestInit).headers);
    expect(url).toContain("after_sequence=3");
    expect(headers.get("last-event-id")).toBe("3");
    // every event exactly once across the reconnect boundary
    expect(events).toEqual([
      [1, "run.started"],
      [2, "message.delta"],
      [3, "tool.started"],
      [4, "tool.completed"],
      [5, "message.delta"],
      [6, "run.completed"],
    ]);
  });

  it("retries a transient 503 and a fetch() network exception, then recovers", async () => {
    const fetchMock = vi
      .fn()
      .mockRejectedValueOnce(new TypeError("fetch failed")) // network drop
      .mockResolvedValueOnce(
        new Response(JSON.stringify({ error: "unavailable" }), { status: 503 }),
      )
      .mockResolvedValueOnce(sseResponse([sseFrame(1, "run.completed", {})]));
    vi.stubGlobal("fetch", fetchMock);

    const events: number[] = [];
    const errors: unknown[] = [];
    await subscribeRunEvents(
      "run-1",
      { onEvent: (e) => events.push(e.sequence), onError: (e) => errors.push(e) },
      new AbortController().signal,
    );

    expect(fetchMock).toHaveBeenCalledTimes(3);
    expect(events).toEqual([1]);
    expect(errors).toEqual([]); // transient failures never reach onError
  });

  it("terminates on 401/403 without retrying", async () => {
    for (const status of [401, 403]) {
      const fetchMock = vi
        .fn()
        .mockResolvedValue(new Response(JSON.stringify({ error: "denied" }), { status }));
      vi.stubGlobal("fetch", fetchMock);
      const errors: unknown[] = [];
      await subscribeRunEvents(
        "run-1",
        { onEvent: () => {}, onError: (e) => errors.push(e) },
        new AbortController().signal,
      );
      expect(fetchMock).toHaveBeenCalledOnce();
      expect(errors).toHaveLength(1);
      expect((errors[0] as ApiError).status).toBe(status);
      vi.unstubAllGlobals();
    }
  });

  it("ends the subscription on an API error instead of spinning", async () => {
    const fetchMock = vi
      .fn()
      .mockResolvedValue(new Response(JSON.stringify({ error: "not found" }), { status: 404 }));
    vi.stubGlobal("fetch", fetchMock);
    const errors: unknown[] = [];
    await subscribeRunEvents(
      "missing-run",
      { onEvent: () => {}, onError: (e) => errors.push(e) },
      new AbortController().signal,
    );
    expect(fetchMock).toHaveBeenCalledOnce();
    expect(errors).toHaveLength(1);
  });

  it("marks only the three run.* terminal types as terminal", () => {
    expect(isTerminalRunEvent("run.completed")).toBe(true);
    expect(isTerminalRunEvent("run.failed")).toBe(true);
    expect(isTerminalRunEvent("run.cancelled")).toBe(true);
    expect(isTerminalRunEvent("run.awaiting_approval")).toBe(false);
    expect(isTerminalRunEvent("run.cancellation_requested")).toBe(false);
  });
});

describe("copilotApi wire surface", () => {
  beforeEach(() => {
    localStorage.clear();
    resolve("tenant-a");
  });
  afterEach(() => vi.unstubAllGlobals());

  it("cancelRun maps the 409 write_in_progress body instead of throwing", async () => {
    const run = { id: "run-1", status: "executing" };
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue(
        new Response(JSON.stringify({ error: "write_in_progress", run, detail: "dispatching" }), {
          status: 409,
        }),
      ),
    );
    const result = await copilotApi.cancelRun("run-1");
    expect(result.writeInProgress).toBe(true);
    expect(result.run.status).toBe("executing");
  });

  it("cancelRun throws an ApiError on a 409 with no run payload", async () => {
    vi.stubGlobal(
      "fetch",
      vi
        .fn()
        .mockResolvedValue(
          new Response(JSON.stringify({ error: "run is already terminal" }), { status: 409 }),
        ),
    );
    const err = await copilotApi.cancelRun("done-run").catch((e: unknown) => e);
    expect(err).toBeInstanceOf(ApiError);
    expect((err as ApiError).kind).toBe("conflict");
  });

  it("cancelRun never fabricates a run from a malformed 409 payload", async () => {
    const malformed = [
      // write_in_progress error but `run` is not an object
      JSON.stringify({ error: "write_in_progress", run: "run-1" }),
      // run object missing required fields
      JSON.stringify({ error: "write_in_progress", run: { id: 42 } }),
      // not JSON at all
      "upstream proxy error",
    ];
    for (const body of malformed) {
      vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response(body, { status: 409 })));
      const err = await copilotApi.cancelRun("run-1").catch((e: unknown) => e);
      expect(err).toBeInstanceOf(ApiError);
      expect((err as ApiError).kind).toBe("conflict");
      vi.unstubAllGlobals();
    }
  });

  it("cancelRun returns writeInProgress=false on a clean cancel", async () => {
    vi.stubGlobal(
      "fetch",
      vi
        .fn()
        .mockResolvedValue(
          new Response(JSON.stringify({ run: { id: "r", status: "cancelled" } }), { status: 200 }),
        ),
    );
    const result = await copilotApi.cancelRun("r");
    expect(result.writeInProgress).toBe(false);
  });

  it("conversationsPage sends the keyset cursor and parses next_cursor", async () => {
    const fetchMock = vi.fn().mockImplementation(() =>
      Promise.resolve(
        new Response(
          JSON.stringify({
            conversations: [{ id: "c2" }],
            next_cursor: { updated_at: "2026-01-01T00:00:00Z", id: "c2" },
          }),
          { status: 200 },
        ),
      ),
    );
    vi.stubGlobal("fetch", fetchMock);
    const page = await copilotApi.conversationsPage({
      cursor: { updated_at: "2026-01-02T00:00:00Z", id: "c1" },
      limit: 10,
    });
    const url = String(fetchMock.mock.calls[0]?.[0]);
    expect(url).toContain("before_updated_at=");
    expect(url).toContain("before_id=c1");
    expect(url).toContain("limit=10");
    expect(page.next_cursor?.id).toBe("c2");
  });

  it("sends x-tenant-id on every copilot call", async () => {
    const fetchMock = vi
      .fn()
      .mockResolvedValue(new Response(JSON.stringify({ run: { id: "x" } }), { status: 200 }));
    vi.stubGlobal("fetch", fetchMock);
    await copilotApi.run("x");
    const headers = new Headers((fetchMock.mock.calls[0]?.[1] as RequestInit).headers);
    expect(headers.get("x-tenant-id")).toBe("tenant-a");
  });
});
