import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { DmPanel } from "./dm-panel";
import {
  RealtimeClient,
  type RealtimeClientDeps,
  type WebSocketLike,
} from "../lib/realtime/client";
import { encryptDm } from "../lib/realtime/crypto";
import type { ChatEnvelope } from "../lib/realtime/envelope";

/**
 * Unit tests for the `Direct_Message` panel (Requirements 13.1, 13.4, 13.5).
 * A `MockWebSocket` drives the injected `RealtimeClient`; WebCrypto is available
 * in the jsdom test environment so real encrypt/decrypt round-trips are used.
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

function makeConnectedClient(overrides: Partial<RealtimeClientDeps> = {}) {
  const client = new RealtimeClient({
    getToken: () => "token-abc",
    getTenantId: () => "tenant-1",
    createWebSocket: (url) => new MockWebSocket(url),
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

describe("DmPanel", () => {
  it("renders decrypted plaintext for a received DM (Req 13.4)", async () => {
    const key = await newChannelKey();
    const ciphertext = await encryptDm(key, "hello there");
    const { client, socket } = makeConnectedClient({ resolveDmKey: () => key });

    render(<DmPanel client={client} recipientUserId="user-9" channelKey={key} />);

    socket().receive({
      action: "send_message",
      scope: "dm",
      authentication_token: "token-abc",
      routing: { recipient_user_id: "me" },
      payload: { encrypted_payload: ciphertext },
    });

    expect(await screen.findByText("hello there")).toBeInTheDocument();
    expect(screen.queryByTestId("dm-undecryptable")).not.toBeInTheDocument();
  });

  it("shows an undecryptable indicator and no plaintext on decryption failure (Req 13.5)", async () => {
    const key = await newChannelKey();
    const wrongKey = await newChannelKey();
    const ciphertext = await encryptDm(key, "top secret");
    const { client, socket } = makeConnectedClient({ resolveDmKey: () => wrongKey });

    render(<DmPanel client={client} recipientUserId="user-9" channelKey={wrongKey} />);

    socket().receive({
      action: "send_message",
      scope: "dm",
      authentication_token: "token-abc",
      routing: { recipient_user_id: "me" },
      payload: { encrypted_payload: ciphertext },
    });

    expect(await screen.findByTestId("dm-undecryptable")).toBeInTheDocument();
    expect(screen.queryByText("top secret")).not.toBeInTheDocument();
  });

  it("encrypts before send — only ciphertext crosses the wire (Req 13.1)", async () => {
    const key = await newChannelKey();
    const { client, socket } = makeConnectedClient({ resolveDmKey: () => key });

    render(<DmPanel client={client} recipientUserId="user-9" channelKey={key} />);

    const secret = "wire-secret-plaintext";
    fireEvent.change(screen.getByTestId("dm-message-input"), {
      target: { value: secret },
    });
    fireEvent.click(screen.getByTestId("dm-send"));

    await waitFor(() => {
      expect(socket().sentEnvelopes.some((e) => e.scope === "dm")).toBe(true);
    });

    const raw = socket().sent.join("");
    expect(raw).not.toContain(secret);

    const dm = socket().sentEnvelopes.find((e) => e.scope === "dm");
    expect(dm?.routing.recipient_user_id).toBe("user-9");
    expect(Object.keys(dm!.payload)).toEqual(["encrypted_payload"]);

    // The sender's own transcript echoes the local plaintext.
    expect(await screen.findByText(secret)).toBeInTheDocument();
  });

  it("disables sending when no channel key is held", () => {
    const { client } = makeConnectedClient();
    render(<DmPanel client={client} recipientUserId="user-9" channelKey={null} />);

    expect(screen.getByTestId("dm-key-missing")).toBeInTheDocument();
    expect(screen.getByTestId("dm-send")).toBeDisabled();
    expect(screen.getByTestId("dm-message-input")).toBeDisabled();
  });
});
