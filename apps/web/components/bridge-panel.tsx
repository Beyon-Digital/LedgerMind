"use client";

/**
 * `Bridge_Panel` — the firm↔tenant bridge messaging surface for the active
 * context (Requirements 12.2, 12.3, 12.4).
 *
 * Responsibilities:
 * - **Send for the active context.** The composer calls
 *   {@link RealtimeClient.sendBridge}, which stamps `scope="bridge"` and
 *   `routing.tenant_id = Active_Tenant_Context` and rides the live token; the
 *   panel never places a sender identity in the envelope (Req 12.2, 12.5 —
 *   enforced by the client).
 * - **Render fanned-out messages.** Every received envelope with
 *   `scope === "bridge"` is appended to the transcript for the active context
 *   (Req 12.3).
 * - **Surface reconnect.** When the client reports `"reconnecting"` after a
 *   drop, the panel shows a reconnecting indicator until the connection is
 *   re-established (Req 12.4).
 *
 * The panel reads its client from the {@link RealtimeProvider} via
 * {@link useRealtime}, or takes one directly through {@link BridgePanelProps.client}
 * so a test can drive it with a mock socket without a provider.
 */

import { useEffect, useRef, useState, type FormEvent } from "react";

import type {
  RealtimeClient,
  RealtimeStatus,
  ReceivedEnvelope,
} from "@/lib/realtime/client";
import { useRealtime } from "@/lib/realtime/provider";

/** One rendered bridge message in the transcript. */
export interface BridgeMessage {
  /** Stable client-side id for the list key. */
  id: string;
  /** The `payload.message_body` text of the fanned-out envelope (Req 12.3). */
  body: string;
  /** Optional linked entity type carried in the envelope payload. */
  associatedEntityType?: string;
  /** Optional linked entity id carried in the envelope payload. */
  associatedEntityId?: string;
}

/** Props for {@link BridgePanel}. */
export interface BridgePanelProps {
  /**
   * An explicit client (tests). When omitted, the panel uses the client from
   * the enclosing {@link RealtimeProvider}.
   */
  client?: RealtimeClient;
}

/** Read `payload.message_body` as a string, defaulting to empty. */
function readBody(env: ReceivedEnvelope): string {
  const body = env.payload?.message_body;
  return typeof body === "string" ? body : "";
}

/** Read an optional string field from the envelope payload. */
function readOptional(env: ReceivedEnvelope, key: string): string | undefined {
  const value = env.payload?.[key];
  return typeof value === "string" ? value : undefined;
}

/**
 * The bridge messaging panel. Renders the transcript of fanned-out bridge
 * messages for the active context, a reconnecting indicator during a drop, and
 * a composer that sends a bridge message for the active context.
 */
export function BridgePanel({ client: injectedClient }: BridgePanelProps): React.JSX.Element {
  const context = useRealtime();
  const client = injectedClient ?? context?.client ?? null;

  const [messages, setMessages] = useState<BridgeMessage[]>([]);
  const [status, setStatus] = useState<RealtimeStatus>("connected");
  const [draft, setDraft] = useState("");

  // Monotonic counter for stable list keys across identical message bodies.
  const seqRef = useRef(0);

  useEffect(() => {
    if (!client) {
      return;
    }
    const onMessage = (env: ReceivedEnvelope) => {
      // Only fanned-out bridge messages belong in this panel (Req 12.3).
      if (env.scope !== "bridge") {
        return;
      }
      seqRef.current += 1;
      const id = `bridge-${Date.now()}-${seqRef.current}`;
      setMessages((prev) => [
        ...prev,
        {
          id,
          body: readBody(env),
          associatedEntityType: readOptional(env, "associated_entity_type"),
          associatedEntityId: readOptional(env, "associated_entity_id"),
        },
      ]);
    };
    const onStatus = (next: RealtimeStatus) => setStatus(next);

    client.onMessage(onMessage);
    client.onStatus(onStatus);
    return () => {
      client.offMessage(onMessage);
      client.offStatus(onStatus);
    };
  }, [client]);

  const handleSubmit = (event: FormEvent<HTMLFormElement>): void => {
    event.preventDefault();
    const body = draft.trim();
    if (body.length === 0 || !client) {
      return;
    }
    // The client attaches scope/tenant/token; the view supplies only the body.
    client.sendBridge({ message_body: body });
    setDraft("");
  };

  const isReconnecting = status === "reconnecting";

  return (
    <section
      className="flex flex-col rounded-md border border-border bg-surface"
      aria-label="Bridge messages"
      data-testid="bridge-panel"
    >
      <header className="flex items-center justify-between border-b border-border px-4 py-3">
        <div>
          <h2 className="text-sm font-semibold text-ink">Bridge</h2>
          <p className="text-xs text-muted">Messages for the active context.</p>
        </div>
        {isReconnecting && (
          <span
            role="status"
            aria-live="polite"
            data-testid="bridge-reconnecting"
            className="rounded-full bg-amber-100 px-2 py-0.5 text-xs font-medium text-amber-700"
          >
            Reconnecting…
          </span>
        )}
      </header>

      <ol
        role="log"
        aria-live="polite"
        aria-label="Bridge message transcript"
        data-testid="bridge-messages"
        className="flex-1 space-y-2 overflow-y-auto px-4 py-3"
      >
        {messages.length === 0 ? (
          <li className="text-xs text-muted">No bridge messages yet.</li>
        ) : (
          messages.map((message) => (
            <li
              key={message.id}
              data-testid="bridge-message"
              className="rounded-md bg-[#F7F9FC] px-3 py-2 text-sm text-ink"
            >
              {message.body}
              {message.associatedEntityType && message.associatedEntityId && (
                <span className="ml-2 text-xs text-muted">
                  ({message.associatedEntityType}: {message.associatedEntityId})
                </span>
              )}
            </li>
          ))
        )}
      </ol>

      <form onSubmit={handleSubmit} className="flex gap-2 border-t border-border px-4 py-3">
        <label className="sr-only" htmlFor="bridge-message-input">
          Bridge message
        </label>
        <input
          id="bridge-message-input"
          data-testid="bridge-message-input"
          type="text"
          value={draft}
          onChange={(event) => setDraft(event.target.value)}
          placeholder="Message the connected context…"
          disabled={!client}
          className="flex-1 rounded-md border border-border px-3 py-1.5 text-sm text-ink outline-none focus:border-accent"
        />
        <button
          type="submit"
          data-testid="bridge-send"
          disabled={!client || draft.trim().length === 0}
          className="rounded-md bg-accent px-3 py-1.5 text-sm font-medium text-white disabled:opacity-50"
        >
          Send
        </button>
      </form>
    </section>
  );
}
