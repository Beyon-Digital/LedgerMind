"use client";

/**
 * Messages route — mounts the `Bridge_Panel` and the `Direct_Message` panel for
 * the active context (Requirements 12.2–12.4, 13.1, 13.4, 13.5).
 *
 * A single {@link RealtimeProvider} owns the `/ws/chat` connection and re-scopes
 * it to the `Active_Tenant_Context` on a context switch (Req 5.6); both panels
 * read that one client. The provider's `resolveDmKey` returns the held
 * conversation key so received DMs are decrypted before they reach the
 * {@link DmPanel} (Req 13.4), and the same key is handed to the panel to encrypt
 * outbound DMs (Req 13.1).
 *
 * Client-side key exchange/derivation is out of scope for the Web_App; the
 * recipient and conversation key are supplied here as held state (initially
 * empty), so the DM composer stays disabled until a key is provisioned by the
 * external key-exchange mechanism.
 */

import { useRef, useState } from "react";

import { BridgePanel } from "@/components/bridge-panel";
import { DmPanel } from "@/components/dm-panel";
import { RealtimeProvider } from "@/lib/realtime/provider";

export default function MessagesPage(): React.JSX.Element {
  // The recipient and the held conversation key come from the (out-of-scope)
  // key-exchange mechanism. They are tracked here so the provider's decrypt
  // path (resolveDmKey) and the panel's encrypt path share one source.
  const [recipientUserId] = useState<string>("");
  const [channelKey] = useState<CryptoKey | null>(null);

  const channelKeyRef = useRef<CryptoKey | null>(channelKey);
  channelKeyRef.current = channelKey;

  return (
    <RealtimeProvider resolveDmKey={() => channelKeyRef.current}>
      <section className="space-y-4">
        <header>
          <h1 className="text-xl font-semibold text-ink">Messages</h1>
          <p className="text-sm text-muted">
            Bridge collaboration and encrypted direct messages for the active
            context.
          </p>
        </header>

        <div className="grid gap-4 lg:grid-cols-2">
          <BridgePanel />
          <DmPanel recipientUserId={recipientUserId} channelKey={channelKey} />
        </div>
      </section>
    </RealtimeProvider>
  );
}
