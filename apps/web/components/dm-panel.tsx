"use client";

/**
 * `Direct_Message` panel — the client-side-encrypted DM surface (Requirements
 * 13.1, 13.4, 13.5).
 *
 * Responsibilities:
 * - **Encrypt before send.** The composer calls
 *   {@link RealtimeClient.sendDm}, which encrypts the plaintext under the
 *   conversation's AES-256 channel key and places only the ciphertext in
 *   `payload.encrypted_payload`; the plaintext never crosses the wire (Req 13.1,
 *   13.2, 13.3 — enforced by the client). The panel keeps a *local* echo of the
 *   sent plaintext for the sender's own transcript.
 * - **Render decrypted plaintext.** Received DM envelopes arrive already
 *   decrypted by the client (`env.plaintext`); the panel renders that plaintext
 *   (Req 13.4).
 * - **Undecryptable indicator.** When a received DM could not be decrypted
 *   (`env.undecryptable`), the panel shows an undecryptable-message indicator
 *   and renders no arbitrary or partial plaintext (Req 13.5).
 *
 * Client-side key exchange/derivation is out of scope; the caller supplies the
 * held per-channel {@link DmPanelProps.channelKey} and the
 * {@link DmPanelProps.recipientUserId}. Without a key, sending is disabled.
 */

import { useEffect, useRef, useState, type FormEvent } from "react";

import type { RealtimeClient, ReceivedEnvelope } from "@/lib/realtime/client";
import { useRealtime } from "@/lib/realtime/provider";

/** One rendered DM in the transcript. */
export interface DmMessage {
  /** Stable client-side id for the list key. */
  id: string;
  /** `"in"` for a received DM, `"out"` for a locally sent one. */
  direction: "in" | "out";
  /** The decrypted (received) or local (sent) plaintext; absent iff undecryptable. */
  plaintext?: string;
  /** `true` iff a received DM could not be decrypted (Req 13.5). */
  undecryptable?: boolean;
}

/** Props for {@link DmPanel}. */
export interface DmPanelProps {
  /**
   * An explicit client (tests). When omitted, the panel uses the client from
   * the enclosing {@link RealtimeProvider}.
   */
  client?: RealtimeClient;
  /** The selected recipient's user id for `routing.recipient_user_id` (Req 13.3). */
  recipientUserId?: string;
  /**
   * The conversation's held AES-256 channel key. Supplied by the (out-of-scope)
   * key-exchange mechanism; when absent, sending is disabled.
   */
  channelKey?: CryptoKey | null;
}

/**
 * The direct-message panel. Renders the decrypted transcript (with an
 * undecryptable indicator for messages that failed to decrypt) and an
 * encrypt-before-send composer.
 */
export function DmPanel({
  client: injectedClient,
  recipientUserId,
  channelKey,
}: DmPanelProps): React.JSX.Element {
  const context = useRealtime();
  const client = injectedClient ?? context?.client ?? null;

  const [messages, setMessages] = useState<DmMessage[]>([]);
  const [draft, setDraft] = useState("");
  const [sendError, setSendError] = useState<string | null>(null);

  const seqRef = useRef(0);
  const nextId = (): string => {
    seqRef.current += 1;
    return `dm-${Date.now()}-${seqRef.current}`;
  };

  useEffect(() => {
    if (!client) {
      return;
    }
    const onMessage = (env: ReceivedEnvelope) => {
      // Only direct messages belong in this panel.
      if (env.scope !== "dm") {
        return;
      }
      setMessages((prev) => [
        ...prev,
        env.undecryptable
          ? { id: nextId(), direction: "in", undecryptable: true }
          : { id: nextId(), direction: "in", plaintext: env.plaintext },
      ]);
    };
    client.onMessage(onMessage);
    return () => client.offMessage(onMessage);
  }, [client]);

  const canSend =
    !!client && !!channelKey && !!recipientUserId && draft.trim().length > 0;

  const handleSubmit = async (event: FormEvent<HTMLFormElement>): Promise<void> => {
    event.preventDefault();
    const plaintext = draft.trim();
    if (plaintext.length === 0 || !client || !channelKey || !recipientUserId) {
      return;
    }
    try {
      setSendError(null);
      // The client encrypts before send; only ciphertext leaves the browser.
      await client.sendDm(recipientUserId, plaintext, channelKey);
      // Local echo of the sender's own plaintext (never derived from the wire).
      setMessages((prev) => [
        ...prev,
        { id: nextId(), direction: "out", plaintext },
      ]);
      setDraft("");
    } catch {
      setSendError("Message could not be sent.");
    }
  };

  const keyMissing = !channelKey || !recipientUserId;

  return (
    <section
      className="flex flex-col rounded-md border border-border bg-surface"
      aria-label="Direct messages"
      data-testid="dm-panel"
    >
      <header className="border-b border-border px-4 py-3">
        <h2 className="text-sm font-semibold text-ink">Direct message</h2>
        <p className="text-xs text-muted">
          End-to-end encrypted in your browser before sending.
        </p>
      </header>

      <ol
        role="log"
        aria-live="polite"
        aria-label="Direct message transcript"
        data-testid="dm-messages"
        className="flex-1 space-y-2 overflow-y-auto px-4 py-3"
      >
        {messages.length === 0 ? (
          <li className="text-xs text-muted">No messages yet.</li>
        ) : (
          messages.map((message) =>
            message.undecryptable ? (
              <li
                key={message.id}
                role="alert"
                data-testid="dm-undecryptable"
                className="rounded-md border border-amber-200 bg-amber-50 px-3 py-2 text-sm italic text-amber-700"
              >
                This message could not be decrypted.
              </li>
            ) : (
              <li
                key={message.id}
                data-testid="dm-message"
                data-direction={message.direction}
                className={
                  message.direction === "out"
                    ? "ml-8 rounded-md bg-accent/10 px-3 py-2 text-sm text-ink"
                    : "mr-8 rounded-md bg-[#F7F9FC] px-3 py-2 text-sm text-ink"
                }
              >
                {message.plaintext}
              </li>
            ),
          )
        )}
      </ol>

      {keyMissing && (
        <p
          data-testid="dm-key-missing"
          className="border-t border-border px-4 py-2 text-xs text-muted"
        >
          A conversation key and recipient are required to send a direct message.
        </p>
      )}

      {sendError && (
        <p role="alert" className="px-4 pt-2 text-xs text-red-600">
          {sendError}
        </p>
      )}

      <form onSubmit={handleSubmit} className="flex gap-2 border-t border-border px-4 py-3">
        <label className="sr-only" htmlFor="dm-message-input">
          Direct message
        </label>
        <input
          id="dm-message-input"
          data-testid="dm-message-input"
          type="text"
          value={draft}
          onChange={(event) => setDraft(event.target.value)}
          placeholder="Write an encrypted message…"
          disabled={!client || keyMissing}
          className="flex-1 rounded-md border border-border px-3 py-1.5 text-sm text-ink outline-none focus:border-accent disabled:opacity-50"
        />
        <button
          type="submit"
          data-testid="dm-send"
          disabled={!canSend}
          className="rounded-md bg-accent px-3 py-1.5 text-sm font-medium text-white disabled:opacity-50"
        >
          Send
        </button>
      </form>
    </section>
  );
}
