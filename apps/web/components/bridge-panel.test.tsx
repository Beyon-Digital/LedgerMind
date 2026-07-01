import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { BridgePanel } from "./bridge-panel";
import {
  RealtimeClient,
  type RealtimeClientDeps,
  type WebSocketLike,
} from "../lib/realtime/client";
import type { ChatEnvelope } from "../lib/realtime/envelope";

/**
 * Unit tests for the `Bridge_Panel` (Requirements 12.2, 12.3, 12.4). A
 * `MockWebSocket` stands in for the native socket so send, fan-out render, and
 * the reconnecting indicator can be exercised without a live server. The panel
 * is driven with an injected `RealtimeClient` (no provider needed).
 */

const WS_OPEN = 1;
const WS_CLOSED = 3;

class MockWebSocket implements WebSocketLike {
  static instances: MockWebSocket[] = [];

  readyState = 0;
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

  open(): void {
    this.readyState = WS_OPEN;
    this.onopen?.({});
  }

  drop(): void {
    this.readyState = WS_CLOSED;
    this.onclose?.({});
  }

  receive(env: unknown): void {
    this.onmessage?.({ data: JSON.stringify(env) });
  }

  get sentEnvelopes(): ChatEnvelope[] {
    return this.sent.map((s) => JSON.parse(s) as ChatEnvelope);
  }
}

function makeConnectedClient(overrides: Partial<RealtimeClientDeps> = {}) {
  const client = new RealtimeClient({
    getToken: () => "token-abc",
    getTenantId: () => "tenant-1",
    createWebSocket: (url) => new MockWebSocket(url),
    // Large delay so a stray reconnect never fires during a test.
    reconnectDelayMs: 1_000_000,
    ...overrides,
  });
  client.connect();
  MockWebSocket.instances[0]!.open();
  return { client, socket: () => MockWebSocket.instances[0]! };
}

beforeEach(() => {
  MockWebSocket.instances = [];
});

afterEach(() => {
  MockWebSocket.instances = [];
});

describe("BridgePanel", () => {
  it("renders a fanned-out bridge message for the active context (Req 12.3)", async () => {
    const { client, socket } = makeConnectedClient();
    render(<BridgePanel client={client} />);

    act(() =>
      socket().receive({
        action: "send_message",
        scope: "bridge",
        authentication_token: "token-abc",
        routing: { tenant_id: "tenant-1" },
        payload: { message_body: "team update" },
      }),
    );

    expect(await screen.findByText("team update")).toBeInTheDocument();
  });

  it("does not render a DM in the bridge transcript", () => {
    const { client, socket } = makeConnectedClient();
    render(<BridgePanel client={client} />);

    socket().receive({
      action: "send_message",
      scope: "dm",
      authentication_token: "token-abc",
      routing: { recipient_user_id: "me" },
      payload: { encrypted_payload: "AAAA" },
    });

    expect(screen.queryByTestId("bridge-message")).not.toBeInTheDocument();
  });

  it("sends a bridge message for the active context (Req 12.2)", () => {
    const { client, socket } = makeConnectedClient();
    render(<BridgePanel client={client} />);

    fireEvent.change(screen.getByTestId("bridge-message-input"), {
      target: { value: "hello team" },
    });
    fireEvent.click(screen.getByTestId("bridge-send"));

    const bridge = socket().sentEnvelopes.find(
      (e) => e.scope === "bridge" && e.action === "send_message",
    );
    expect(bridge?.routing.tenant_id).toBe("tenant-1");
    expect(bridge?.authentication_token).toBe("token-abc");
    expect(bridge?.payload).toEqual({ message_body: "hello team" });
    // The composer clears after sending.
    expect(screen.getByTestId("bridge-message-input")).toHaveValue("");
  });

  it("shows a reconnecting indicator when the connection drops (Req 12.4)", async () => {
    const { client, socket } = makeConnectedClient();
    render(<BridgePanel client={client} />);

    expect(screen.queryByTestId("bridge-reconnecting")).not.toBeInTheDocument();

    act(() => socket().drop());

    expect(await screen.findByTestId("bridge-reconnecting")).toBeInTheDocument();
  });
});
