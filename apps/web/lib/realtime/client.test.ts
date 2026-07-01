import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { RealtimeClient, type RealtimeClientDeps, type WebSocketLike } from "./client";
import { encryptDm } from "./crypto";
import type { ChatEnvelope } from "./envelope";

/**
 * Unit tests for the `RealtimeClient` (Requirements 12.4, 13.4, 13.5, 5.6). A
 * `MockWebSocket` stands in for the native socket so connect/close, reconnect
 * on an unexpected drop, tenant re-scoping, and DM decrypt/undecryptable
 * handling can be exercised deterministically. The exhaustive DM and envelope
 * properties live in tasks 14.4/14.5; the bridge send/receive + reconnect
 * INTEGRATION test lives in task 14.6.
 */

const WS_OPEN = 1;
const WS_CLOSED = 3;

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

async function newChannelKey(): Promise<CryptoKey> {
  return crypto.subtle.generateKey({ name: "AES-GCM", length: 256 }, true, [
    "encrypt",
    "decrypt",
  ]);
}

/** Non-null accessor for a mock socket by creation order. */
function ws(index: number): MockWebSocket {
  const socket = MockWebSocket.instances[index];
  if (!socket) {
    throw new Error(`No MockWebSocket at index ${index}`);
  }
  return socket;
}

/** Non-null accessor for a received message by index. */
function msg<T>(list: T[], index: number): T {
  const item = list[index];
  if (item === undefined) {
    throw new Error(`No message at index ${index}`);
  }
  return item;
}

function makeClient(overrides: Partial<RealtimeClientDeps> = {}) {
  let tenantId = "tenant-1";
  const deps = {
    getToken: () => "token-abc",
    getTenantId: () => tenantId,
    createWebSocket: (url: string) => new MockWebSocket(url),
    reconnectDelayMs: 10,
    ...overrides,
  };
  const client = new RealtimeClient(deps);
  return {
    client,
    setTenant: (id: string) => {
      tenantId = id;
    },
  };
}

beforeEach(() => {
  MockWebSocket.instances = [];
  vi.useFakeTimers();
});

afterEach(() => {
  vi.useRealTimers();
});

describe("RealtimeClient connection lifecycle", () => {
  it("emits 'connected' when the socket opens", () => {
    const statuses: string[] = [];
    const { client } = makeClient();
    client.onStatus((s) => statuses.push(s));

    client.connect();
    ws(0).open();

    expect(statuses).toContain("connected");
  });

  it("emits 'closed' on an explicit close and does not reconnect", () => {
    const statuses: string[] = [];
    const { client } = makeClient();
    client.onStatus((s) => statuses.push(s));

    client.connect();
    ws(0).open();
    client.close();

    expect(statuses.at(-1)).toBe("closed");

    vi.advanceTimersByTime(1000);
    expect(MockWebSocket.instances).toHaveLength(1); // no reconnect
  });
});

describe("RealtimeClient reconnect on drop (Req 12.4)", () => {
  it("emits 'reconnecting' on an unexpected drop then 'connected' when re-established", () => {
    const statuses: string[] = [];
    const { client } = makeClient();
    client.onStatus((s) => statuses.push(s));

    client.connect();
    ws(0).open();
    ws(0).drop();

    expect(statuses).toContain("reconnecting");
    expect(MockWebSocket.instances).toHaveLength(1);

    vi.advanceTimersByTime(10);
    expect(MockWebSocket.instances).toHaveLength(2); // reconnect attempted

    ws(1).open();
    expect(statuses.at(-1)).toBe("connected");
  });

  it("stays reconnecting across repeated failed attempts until it succeeds", () => {
    const statuses: string[] = [];
    const { client } = makeClient();
    client.onStatus((s) => statuses.push(s));

    client.connect();
    ws(0).open();
    ws(0).drop();

    vi.advanceTimersByTime(10);
    ws(1).drop(); // second attempt also fails
    vi.advanceTimersByTime(10);

    expect(MockWebSocket.instances).toHaveLength(3);
    ws(2).open();
    expect(statuses.at(-1)).toBe("connected");
  });
});

describe("RealtimeClient tenant re-scoping (Req 5.6)", () => {
  it("subscribes to the active tenant on connect", () => {
    const { client } = makeClient();
    client.connect();
    ws(0).open();

    const subscribe = ws(0).sentEnvelopes.find((e) => e.action === "subscribe");
    expect(subscribe?.routing.tenant_id).toBe("tenant-1");
  });

  it("unsubscribes the old tenant and subscribes the new on a context switch", () => {
    const { client, setTenant } = makeClient();
    client.connect();
    const socket = ws(0);
    socket.open();

    setTenant("tenant-2");
    client.resubscribe();

    const actions = socket.sentEnvelopes.map((e) => `${e.action}:${e.routing.tenant_id}`);
    expect(actions).toContain("unsubscribe:tenant-1");
    expect(actions).toContain("subscribe:tenant-2");
  });

  it("re-scopes to the active tenant after a reconnect", () => {
    const { client, setTenant } = makeClient();
    client.connect();
    ws(0).open();
    ws(0).drop();

    setTenant("tenant-3");
    vi.advanceTimersByTime(10);
    ws(1).open();

    const subscribe = ws(1).sentEnvelopes.find((e) => e.action === "subscribe");
    expect(subscribe?.routing.tenant_id).toBe("tenant-3");
  });
});

describe("RealtimeClient bridge/DM send", () => {
  it("sends a bridge envelope scoped to the active tenant with the token", () => {
    const { client } = makeClient();
    client.connect();
    ws(0).open();

    client.sendBridge({ message_body: "hi team" });

    const bridge = ws(0).sentEnvelopes.find(
      (e) => e.scope === "bridge" && e.action === "send_message",
    );
    expect(bridge?.routing.tenant_id).toBe("tenant-1");
    expect(bridge?.authentication_token).toBe("token-abc");
    expect(bridge?.payload).toEqual({ message_body: "hi team" });
  });

  it("sends only ciphertext for a DM (no plaintext on the wire) (Req 13.1-13.3)", async () => {
    const key = await newChannelKey();
    const { client } = makeClient();
    client.connect();
    ws(0).open();

    const secret = "wire-secret-plaintext";
    await client.sendDm("user-9", secret, key);

    const raw = ws(0).sent.join("");
    expect(raw).not.toContain(secret);

    const dm = ws(0).sentEnvelopes.find((e) => e.scope === "dm");
    expect(dm?.routing.recipient_user_id).toBe("user-9");
    expect(Object.keys(dm!.payload)).toEqual(["encrypted_payload"]);
  });

  it("buffers sends made while disconnected and flushes them on open", () => {
    const { client } = makeClient();
    client.connect();
    // Socket not opened yet — send should buffer.
    client.sendBridge({ message_body: "queued" });
    expect(ws(0).sent).toHaveLength(0);

    ws(0).open();
    const bodies = ws(0)
      .sentEnvelopes.filter((e) => e.scope === "bridge" && e.action === "send_message")
      .map((e) => e.payload.message_body);
    expect(bodies).toContain("queued");
  });
});

describe("RealtimeClient DM receive (Req 13.4, 13.5)", () => {
  it("decrypts a received DM and delivers the plaintext", async () => {
    const key = await newChannelKey();
    const ciphertext = await encryptDm(key, "hello there");

    const received: Array<{ plaintext?: string; undecryptable?: boolean }> = [];
    const { client } = makeClient({ resolveDmKey: () => key });
    client.onMessage((env) => received.push(env));
    client.connect();
    ws(0).open();

    ws(0).receive({
      action: "send_message",
      scope: "dm",
      authentication_token: "token-abc",
      routing: { recipient_user_id: "me" },
      payload: { encrypted_payload: ciphertext },
    });

    await vi.waitFor(() => expect(received).toHaveLength(1));
    expect(msg(received, 0).plaintext).toBe("hello there");
    expect(msg(received, 0).undecryptable).toBeUndefined();
  });

  it("flags an undecryptable DM without rendering partial plaintext on wrong key", async () => {
    const key = await newChannelKey();
    const wrongKey = await newChannelKey();
    const ciphertext = await encryptDm(key, "top secret");

    const received: Array<{ plaintext?: string; undecryptable?: boolean }> = [];
    const { client } = makeClient({ resolveDmKey: () => wrongKey });
    client.onMessage((env) => received.push(env));
    client.connect();
    ws(0).open();

    ws(0).receive({
      action: "send_message",
      scope: "dm",
      authentication_token: "token-abc",
      routing: { recipient_user_id: "me" },
      payload: { encrypted_payload: ciphertext },
    });

    await vi.waitFor(() => expect(received).toHaveLength(1));
    expect(msg(received, 0).undecryptable).toBe(true);
    expect(msg(received, 0).plaintext).toBeUndefined();
  });

  it("flags a DM undecryptable when no key can be resolved", async () => {
    const received: Array<{ plaintext?: string; undecryptable?: boolean }> = [];
    const { client } = makeClient({ resolveDmKey: () => null });
    client.onMessage((env) => received.push(env));
    client.connect();
    ws(0).open();

    ws(0).receive({
      action: "send_message",
      scope: "dm",
      authentication_token: "token-abc",
      routing: { recipient_user_id: "me" },
      payload: { encrypted_payload: "AAAABBBBCCCCDDDD" },
    });

    await vi.waitFor(() => expect(received).toHaveLength(1));
    expect(msg(received, 0).undecryptable).toBe(true);
    expect(msg(received, 0).plaintext).toBeUndefined();
  });

  it("passes a bridge message through unchanged", () => {
    const received: ChatEnvelope[] = [];
    const { client } = makeClient();
    client.onMessage((env) => received.push(env));
    client.connect();
    ws(0).open();

    ws(0).receive({
      action: "send_message",
      scope: "bridge",
      authentication_token: "token-abc",
      routing: { tenant_id: "tenant-1" },
      payload: { message_body: "team update" },
    });

    expect(received).toHaveLength(1);
    expect(msg(received, 0).payload.message_body).toBe("team update");
  });
});
