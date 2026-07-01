import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { BridgePanel } from "./bridge-panel";
import { RealtimeClient, type WebSocketLike } from "../lib/realtime/client";
import type { ChatEnvelope } from "../lib/realtime/envelope";

/**
 * INTEGRATION test for bridge send/receive and reconnect (Req 12.2, 12.3, 12.4).
 *
 * Unlike the unit suites (which exercise the `Bridge_Panel` view and the
 * `RealtimeClient` transport in isolation), this drives the *real* `BridgePanel`
 * wired to a *real* `RealtimeClient` end to end over a controllable
 * `MockWebSocket`. Nothing about the client or the panel is stubbed — only the
 * native socket is replaced so the flow runs without a live `/ws/chat` server:
 *
 * - A composer send travels view → client → wire and lands as the correct
 *   `scope="bridge"` envelope (routing tenant + token attached by the client,
 *   body from the view) (Req 12.2).
 * - A frame delivered over the socket is decoded by the client, fanned out to
 *   the panel's message handler, and rendered in the transcript (Req 12.3).
 * - A drop drives the client's reconnect state machine, which the panel
 *   surfaces as the reconnecting indicator until the backoff fires, a fresh
 *   socket opens, and the indicator clears (Req 12.4).
 */

const WS_OPEN = 1;
const WS_CLOSED = 3;

const TOKEN = "token-xyz";
const ACTIVE_TENANT = "tenant-active";

/** A controllable in-memory WebSocket honoring the client's `WebSocketLike`. */
class MockWebSocket implements WebSocketLike {
  static instances: MockWebSocket[] = [];

  readyState = 0; // CONNECTING
  onopen: ((event: unknown) => void) | null = null;
  onclose: ((event: unknown) => void) | null = null;
  onmessage: ((event: { data: unknown }) => void) | null = null;
  onerror: ((event: unknown) => void) | null = null;
  readonly sent: string[] = [];

  constructor(readonly url: string) {
    MockWebSocket.instances.push(this);
  }

  send(data: string): void {
    this.sent.push(data);
  }

  close(): void {
    this.readyState = WS_CLOSED;
  }

  /** Simulate the socket finishing its handshake. */
  open(): void {
    this.readyState = WS_OPEN;
    this.onopen?.({});
  }

  /** Simulate an unexpected drop (server/network initiated). */
  drop(): void {
    this.readyState = WS_CLOSED;
    this.onclose?.({});
  }

  /** Deliver an inbound frame to the client. */
  receive(env: unknown): void {
    this.onmessage?.({ data: JSON.stringify(env) });
  }

  get sentEnvelopes(): ChatEnvelope[] {
    return this.sent.map((s) => JSON.parse(s) as ChatEnvelope);
  }
}

/** Non-null accessor for a mock socket by creation order. */
function ws(index: number): MockWebSocket {
  const socket = MockWebSocket.instances[index];
  if (!socket) {
    throw new Error(`No MockWebSocket at index ${index}`);
  }
  return socket;
}

const RECONNECT_DELAY_MS = 1_000;

/** A real client backed by the mock socket, scoped to the active tenant/token. */
function makeClient() {
  return new RealtimeClient({
    getToken: () => TOKEN,
    getTenantId: () => ACTIVE_TENANT,
    createWebSocket: (url) => new MockWebSocket(url),
    reconnectDelayMs: RECONNECT_DELAY_MS,
  });
}

beforeEach(() => {
  MockWebSocket.instances = [];
});

afterEach(() => {
  MockWebSocket.instances = [];
});

describe("BridgePanel + RealtimeClient integration (Req 12.2, 12.3, 12.4)", () => {
  it("a composer send emits a correctly-scoped bridge envelope on the wire (Req 12.2)", () => {
    const client = makeClient();
    client.connect();
    act(() => ws(0).open());

    render(<BridgePanel client={client} />);

    fireEvent.change(screen.getByTestId("bridge-message-input"), {
      target: { value: "reconcile invoice #42" },
    });
    fireEvent.click(screen.getByTestId("bridge-send"));

    // The client — not the view — attaches scope, routing tenant, and token.
    const bridge = ws(0).sentEnvelopes.find(
      (e) => e.scope === "bridge" && e.action === "send_message",
    );
    expect(bridge).toBeDefined();
    expect(bridge?.scope).toBe("bridge");
    expect(bridge?.routing.tenant_id).toBe(ACTIVE_TENANT);
    expect(bridge?.authentication_token).toBe(TOKEN);
    expect(bridge?.payload).toEqual({ message_body: "reconcile invoice #42" });
    // No client-supplied sender identity rides the envelope (Req 12.5 guardrail).
    expect(bridge?.payload).not.toHaveProperty("sender_id");
    expect(bridge?.payload).not.toHaveProperty("sender_user_id");

    // The composer clears after a successful send.
    expect(screen.getByTestId("bridge-message-input")).toHaveValue("");
  });

  it("a fanned-out bridge message received over the socket renders in the transcript (Req 12.3)", () => {
    const client = makeClient();
    client.connect();
    act(() => ws(0).open());

    render(<BridgePanel client={client} />);

    // Nothing in the transcript before any fan-out arrives.
    expect(screen.queryByTestId("bridge-message")).not.toBeInTheDocument();

    act(() =>
      ws(0).receive({
        action: "send_message",
        scope: "bridge",
        authentication_token: TOKEN,
        routing: { tenant_id: ACTIVE_TENANT },
        payload: { message_body: "partner approved the batch" },
      }),
    );

    const transcript = screen.getByTestId("bridge-messages");
    const rendered = within(transcript).getByTestId("bridge-message");
    expect(rendered).toHaveTextContent("partner approved the batch");
  });

  it("a drop shows the reconnecting indicator until a reconnect re-establishes the socket (Req 12.4)", () => {
    vi.useFakeTimers();
    try {
      const client = makeClient();
      client.connect();
      act(() => ws(0).open());

      render(<BridgePanel client={client} />);

      // Healthy connection: no reconnecting indicator.
      expect(screen.queryByTestId("bridge-reconnecting")).not.toBeInTheDocument();

      // The socket drops unexpectedly while the panel is open.
      act(() => ws(0).drop());

      expect(screen.getByTestId("bridge-reconnecting")).toBeInTheDocument();
      // No reconnect socket exists yet — the backoff has not elapsed.
      expect(MockWebSocket.instances).toHaveLength(1);

      // The backoff elapses: the client opens a fresh socket, still reconnecting.
      act(() => {
        vi.advanceTimersByTime(RECONNECT_DELAY_MS);
      });
      expect(MockWebSocket.instances).toHaveLength(2);
      expect(screen.getByTestId("bridge-reconnecting")).toBeInTheDocument();

      // The reconnect handshake completes: the indicator clears.
      act(() => ws(1).open());
      expect(screen.queryByTestId("bridge-reconnecting")).not.toBeInTheDocument();

      // The re-established connection carries traffic again.
      act(() =>
        ws(1).receive({
          action: "send_message",
          scope: "bridge",
          authentication_token: TOKEN,
          routing: { tenant_id: ACTIVE_TENANT },
          payload: { message_body: "back online" },
        }),
      );
      expect(
        within(screen.getByTestId("bridge-messages")).getByText("back online"),
      ).toBeInTheDocument();
    } finally {
      vi.useRealTimers();
    }
  });
});
