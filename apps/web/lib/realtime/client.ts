/**
 * `RealtimeClient` — the `/ws/chat` connection and `ChatEnvelope` send/receive
 * port (Requirements 12.1–12.5, 13.1–13.5, 5.6).
 *
 * This is the outbound realtime port toward spec-3's `/ws/chat`. It owns a
 * single native `WebSocket`, serializes `ChatEnvelope`s onto it, and surfaces
 * received messages to the UI. It enforces the load-bearing realtime
 * invariants at the transport boundary:
 *
 * - **Identity + scope are attached by the client, never by a view.** Every
 *   outbound envelope carries the live `Auth_Session` token in
 *   `authentication_token` (Req 12.1) and bridge/subscription routing uses the
 *   live `Active_Tenant_Context` (Req 12.2); the client never places a sender
 *   identity in the envelope (Req 12.5) — the server derives it from the token.
 * - **A drop while open self-heals.** If the socket closes without an explicit
 *   {@link RealtimeClient.close} call, the client emits a `"reconnecting"`
 *   status, retries until re-established, then emits `"connected"` and
 *   re-scopes its subscriptions (Req 12.4, 5.6).
 * - **Only ciphertext crosses the wire for a DM, and undecryptable receipts
 *   never render arbitrary plaintext.** {@link RealtimeClient.sendDm} encrypts
 *   before send and transmits only the ciphertext (Req 13.1–13.3); a received
 *   DM is decrypted with the channel key, and on any failure the delivered
 *   message is flagged `undecryptable` with no `plaintext` (Req 13.4, 13.5).
 *
 * Connection URL is configurable via `NEXT_PUBLIC_WS_URL` (default `/ws/chat`).
 * The `WebSocket` implementation is injectable via {@link
 * RealtimeClientDeps.createWebSocket} so tests can drive a mock socket without a
 * live server; it defaults to `globalThis.WebSocket`.
 */

import { decryptDm, encryptDm } from "./crypto";
import {
  buildBridgeEnvelope,
  buildDmEnvelope,
  type BridgeBody,
  type ChatEnvelope,
} from "./envelope";

/** The default `/ws/chat` endpoint; overridable per deployment via the env var. */
const DEFAULT_WS_URL = process.env.NEXT_PUBLIC_WS_URL ?? "/ws/chat";

/** Default backoff before a reconnect attempt after a drop, in milliseconds. */
const DEFAULT_RECONNECT_DELAY_MS = 1_000;

/** The `WebSocket.OPEN` ready-state constant (native `WebSocket` uses `1`). */
const WS_OPEN = 1;

/** The connection status surfaced to the UI (e.g. the `Bridge_Panel`). */
export type RealtimeStatus = "connected" | "reconnecting" | "closed";

/**
 * The minimal `WebSocket` surface the client depends on. The native browser
 * `WebSocket` satisfies this; a test can supply any object with these members,
 * which is why the client never touches the concrete `WebSocket` type directly.
 */
export interface WebSocketLike {
  send(data: string): void;
  close(): void;
  readyState: number;
  onopen: ((event: unknown) => void) | null;
  onclose: ((event: unknown) => void) | null;
  onmessage: ((event: { data: unknown }) => void) | null;
  onerror: ((event: unknown) => void) | null;
}

/**
 * A message delivered to an {@link RealtimeClient.onMessage} subscriber. It is
 * a superset of {@link ChatEnvelope}: for a received DM the client attaches the
 * decrypted `plaintext` on success, or sets `undecryptable` on failure — never
 * both, and never a partial plaintext (Req 13.4, 13.5).
 */
export interface ReceivedEnvelope extends ChatEnvelope {
  /** The decrypted DM plaintext; present iff decryption succeeded (Req 13.4). */
  plaintext?: string;
  /** `true` iff a received DM could not be decrypted (Req 13.5). */
  undecryptable?: boolean;
}

/**
 * The live-state accessors and injectable collaborators the client depends on.
 * The provider backs `getToken`/`getTenantId` with refs into the `Auth_Session`
 * and `Active_Tenant_Context` so the client instance is stable while always
 * reading the current token / active tenant.
 */
export interface RealtimeClientDeps {
  /** The current bearer token, or `null` when no session is held (Req 12.1). */
  getToken(): string | null;
  /** The live Active_Tenant_Context tenant id used for bridge routing (Req 12.2). */
  getTenantId(): string;
  /**
   * Resolves the per-channel AES-256 key for a received DM envelope. DM key
   * exchange is out of scope for the Web_App; the caller supplies the held key.
   * Returning `null`/`undefined` (or throwing) means the message cannot be
   * decrypted and is surfaced as undecryptable (Req 13.5).
   */
  resolveDmKey?: (
    env: ChatEnvelope,
  ) => CryptoKey | Promise<CryptoKey> | null | undefined | Promise<CryptoKey | null | undefined>;
  /** Optional endpoint override; defaults to {@link DEFAULT_WS_URL}. */
  url?: string;
  /**
   * Factory for the underlying socket. Defaults to `globalThis.WebSocket`.
   * Injected in tests to drive a mock socket deterministically.
   */
  createWebSocket?: (url: string) => WebSocketLike;
  /** Backoff before a reconnect attempt; defaults to {@link DEFAULT_RECONNECT_DELAY_MS}. */
  reconnectDelayMs?: number;
}

/** The action verb stamped on subscription-control envelopes. */
const SUBSCRIBE_ACTION = "subscribe";
/** The action verb stamped on unsubscription-control envelopes. */
const UNSUBSCRIBE_ACTION = "unsubscribe";

/**
 * The `/ws/chat` realtime client. Construct with the live-state accessors, then
 * {@link connect}. Register {@link onMessage}/{@link onStatus} handlers to
 * observe traffic and connection state.
 */
export class RealtimeClient {
  private readonly deps: RealtimeClientDeps;
  private readonly url: string;
  private readonly reconnectDelayMs: number;
  private readonly makeSocket: (url: string) => WebSocketLike;

  private socket: WebSocketLike | null = null;
  private explicitlyClosed = false;
  private reconnectTimer: ReturnType<typeof setTimeout> | null = null;

  /** The tenant our subscription is currently scoped to, or `null` if unscoped. */
  private subscribedTenant: string | null = null;
  /** The last status emitted, so we don't spam identical transitions. */
  private lastStatus: RealtimeStatus | null = null;

  /** Envelopes accumulated while the socket is not open; flushed on `open`. */
  private readonly outbox: string[] = [];

  private readonly messageHandlers = new Set<(env: ReceivedEnvelope) => void>();
  private readonly statusHandlers = new Set<(status: RealtimeStatus) => void>();

  constructor(deps: RealtimeClientDeps) {
    this.deps = deps;
    this.url = deps.url ?? DEFAULT_WS_URL;
    this.reconnectDelayMs = deps.reconnectDelayMs ?? DEFAULT_RECONNECT_DELAY_MS;
    this.makeSocket =
      deps.createWebSocket ??
      ((url: string) => new (globalThis.WebSocket as unknown as {
        new (u: string): WebSocketLike;
      })(url));
  }

  /**
   * Open the `/ws/chat` connection. Idempotent while a socket already exists.
   * On open the client emits `"connected"`, flushes any buffered sends, and
   * re-scopes its subscription to the active tenant (Req 5.6).
   */
  connect(): void {
    this.explicitlyClosed = false;
    if (this.socket) {
      return;
    }
    this.openSocket();
  }

  /**
   * Close the connection at the caller's request. This suppresses reconnect and
   * emits `"closed"` (Req 12.4 — reconnect applies only to an unexpected drop).
   */
  close(): void {
    this.explicitlyClosed = true;
    this.clearReconnectTimer();
    this.subscribedTenant = null;

    const socket = this.socket;
    this.socket = null;
    if (socket) {
      // Detach handlers so the impending close doesn't trigger reconnect.
      socket.onopen = null;
      socket.onclose = null;
      socket.onmessage = null;
      socket.onerror = null;
      try {
        socket.close();
      } catch {
        // A socket that never opened may throw on close; the intent still holds.
      }
    }
    this.emitStatus("closed");
  }

  /**
   * Send a bridge message: `scope="bridge"`, `routing.tenant_id` set to the
   * live Active_Tenant_Context, and the body in `payload`. The token rides
   * `authentication_token`; no sender identity is included (Req 12.2, 12.5).
   */
  sendBridge(body: BridgeBody): void {
    const token = this.requireToken();
    const env = buildBridgeEnvelope(token, this.deps.getTenantId(), body);
    this.transmit(env);
  }

  /**
   * Encrypt `plaintext` under the channel `key` and send a DM: `scope="dm"`,
   * `routing.recipient_user_id` set, and only the ciphertext in
   * `payload.encrypted_payload`. Resolves once the ciphertext has been enqueued
   * or sent; the plaintext never crosses the wire (Req 13.1, 13.2, 13.3).
   */
  async sendDm(recipientUserId: string, plaintext: string, key: CryptoKey): Promise<void> {
    const token = this.requireToken();
    const ciphertext = await encryptDm(key, plaintext);
    const env = buildDmEnvelope(token, recipientUserId, ciphertext);
    this.transmit(env);
  }

  /** Register a handler for received (bridge or DM) messages. */
  onMessage(cb: (env: ReceivedEnvelope) => void): void {
    this.messageHandlers.add(cb);
  }

  /** Remove a previously registered {@link onMessage} handler. */
  offMessage(cb: (env: ReceivedEnvelope) => void): void {
    this.messageHandlers.delete(cb);
  }

  /** Register a handler for connection-status transitions. */
  onStatus(cb: (status: RealtimeStatus) => void): void {
    this.statusHandlers.add(cb);
  }

  /** Remove a previously registered {@link onStatus} handler. */
  offStatus(cb: (status: RealtimeStatus) => void): void {
    this.statusHandlers.delete(cb);
  }

  /**
   * Re-scope the realtime subscription to the current Active_Tenant_Context,
   * called when the context switches while a subscription is active (Req 5.6).
   * If the socket is not open the new scope takes effect on the next `open`.
   */
  resubscribe(): void {
    const tenantId = this.deps.getTenantId();
    if (!this.isOpen()) {
      // Not connected yet — the next `open` will subscribe to the live tenant.
      this.subscribedTenant = null;
      return;
    }
    if (this.subscribedTenant === tenantId) {
      return;
    }
    const token = this.deps.getToken();
    if (!token) {
      return;
    }
    if (this.subscribedTenant !== null) {
      this.sendRaw(this.buildSubscriptionEnvelope(UNSUBSCRIBE_ACTION, token, this.subscribedTenant));
    }
    this.sendRaw(this.buildSubscriptionEnvelope(SUBSCRIBE_ACTION, token, tenantId));
    this.subscribedTenant = tenantId;
  }

  /**
   * Alias for {@link resubscribe}: react to an Active_Tenant_Context change by
   * re-scoping the subscription to the (now current) active tenant (Req 5.6).
   */
  setActiveTenant(): void {
    this.resubscribe();
  }

  // --- internals -----------------------------------------------------------

  private openSocket(): void {
    const socket = this.makeSocket(this.url);
    this.socket = socket;

    socket.onopen = () => {
      this.emitStatus("connected");
      // Re-scope to the live tenant on (re)connect (Req 5.6), then flush any
      // sends buffered while the socket was down.
      this.subscribedTenant = null;
      this.resubscribe();
      this.flushOutbox();
    };

    socket.onmessage = (event: { data: unknown }) => {
      void this.handleRawMessage(event.data);
    };

    socket.onerror = () => {
      // Errors are surfaced as the ensuing close; no separate status.
    };

    socket.onclose = () => {
      this.socket = null;
      this.subscribedTenant = null;
      if (this.explicitlyClosed) {
        return; // `close()` already emitted "closed".
      }
      // An unexpected drop: announce reconnecting and retry until re-established.
      this.emitStatus("reconnecting");
      this.scheduleReconnect();
    };
  }

  private scheduleReconnect(): void {
    if (this.reconnectTimer !== null || this.explicitlyClosed) {
      return;
    }
    this.reconnectTimer = setTimeout(() => {
      this.reconnectTimer = null;
      if (this.explicitlyClosed || this.socket) {
        return;
      }
      this.openSocket();
    }, this.reconnectDelayMs);
  }

  private clearReconnectTimer(): void {
    if (this.reconnectTimer !== null) {
      clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
  }

  /**
   * Decode an inbound frame and deliver it. Bridge messages pass through; DM
   * messages are decrypted with the resolved channel key, and any failure
   * yields an `undecryptable` receipt with no plaintext (Req 13.4, 13.5).
   */
  private async handleRawMessage(data: unknown): Promise<void> {
    const env = this.parseEnvelope(data);
    if (!env) {
      return; // Ignore malformed frames rather than crash the connection.
    }

    if (env.scope !== "dm") {
      this.emitMessage(env);
      return;
    }

    const ciphertext = env.payload?.encrypted_payload;
    if (typeof ciphertext !== "string") {
      // A DM with no ciphertext cannot be rendered — flag it undecryptable.
      this.emitMessage({ ...env, undecryptable: true });
      return;
    }

    try {
      const key = await this.deps.resolveDmKey?.(env);
      if (!key) {
        this.emitMessage({ ...env, undecryptable: true });
        return;
      }
      const plaintext = await decryptDm(key, ciphertext);
      this.emitMessage({ ...env, plaintext });
    } catch {
      // Wrong key, tampered payload, malformed base64 — never guess plaintext.
      this.emitMessage({ ...env, undecryptable: true });
    }
  }

  private parseEnvelope(data: unknown): (ChatEnvelope & { payload: Record<string, unknown> }) | null {
    const text =
      typeof data === "string"
        ? data
        : data != null && typeof (data as { toString?: () => string }).toString === "function"
          ? String(data)
          : null;
    if (text === null) {
      return null;
    }
    try {
      const parsed = JSON.parse(text) as unknown;
      if (
        typeof parsed === "object" &&
        parsed !== null &&
        "scope" in parsed &&
        "payload" in parsed
      ) {
        const env = parsed as ChatEnvelope;
        if (typeof env.payload !== "object" || env.payload === null) {
          return null;
        }
        return env as ChatEnvelope & { payload: Record<string, unknown> };
      }
      return null;
    } catch {
      return null;
    }
  }

  private buildSubscriptionEnvelope(
    action: string,
    token: string,
    tenantId: string,
  ): ChatEnvelope {
    return {
      action,
      scope: "bridge",
      authentication_token: token,
      routing: { tenant_id: tenantId },
      payload: {},
    };
  }

  /** Send an envelope now if the socket is open, else buffer it for the next open. */
  private transmit(env: ChatEnvelope): void {
    const serialized = JSON.stringify(env);
    if (this.isOpen()) {
      this.socket!.send(serialized);
    } else {
      this.outbox.push(serialized);
    }
  }

  private sendRaw(env: ChatEnvelope): void {
    if (this.isOpen()) {
      this.socket!.send(JSON.stringify(env));
    }
  }

  private flushOutbox(): void {
    if (!this.isOpen()) {
      return;
    }
    while (this.outbox.length > 0) {
      const message = this.outbox.shift()!;
      this.socket!.send(message);
    }
  }

  private isOpen(): boolean {
    return this.socket !== null && this.socket.readyState === WS_OPEN;
  }

  private requireToken(): string {
    const token = this.deps.getToken();
    if (!token) {
      throw new Error("Cannot send a ChatEnvelope without an Auth_Session token");
    }
    return token;
  }

  private emitMessage(env: ReceivedEnvelope): void {
    for (const handler of this.messageHandlers) {
      handler(env);
    }
  }

  private emitStatus(status: RealtimeStatus): void {
    if (status === this.lastStatus) {
      return;
    }
    this.lastStatus = status;
    for (const handler of this.statusHandlers) {
      handler(status);
    }
  }
}
