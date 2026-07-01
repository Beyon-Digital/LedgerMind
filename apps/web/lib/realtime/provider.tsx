"use client";

/**
 * `RealtimeProvider` — mounts a single {@link RealtimeClient} wired to the live
 * `Auth_Session` and `Active_Tenant_Context`, and re-scopes it whenever the
 * active tenant or request epoch changes (Requirements 12.1, 12.2, 5.6).
 *
 * The provider owns the connection lifecycle so the views below it
 * (`Bridge_Panel`, `Direct_Message` panel) stay declarative: it opens the
 * `/ws/chat` connection on mount, calls {@link RealtimeClient.resubscribe} on
 * every context switch so the subscription tracks the live tenant (Req 5.6),
 * and closes the connection on unmount.
 *
 * Like the `GraphQLProvider`, the client instance is created once and reads the
 * live token/tenant through refs, so a session or context change never tears
 * the socket down — it only re-scopes it. Every outbound envelope therefore
 * carries the *current* bearer (Req 12.1) and bridge sends route to the
 * *current* tenant (Req 12.2).
 *
 * For tests, an already-constructed {@link RealtimeClient} (typically wired to a
 * mock `WebSocket`) can be injected via {@link RealtimeProviderProps.client};
 * an injected client's lifecycle is owned by the test, so the provider neither
 * reconnects nor closes it on unmount. The `createWebSocket`/`resolveDmKey`/
 * `reconnectDelayMs`/`url` deps are also forwarded when the provider builds its
 * own client, so a mock socket or channel-key resolver can be supplied without
 * a live server.
 */

import {
  createContext,
  createElement,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";

import {
  RealtimeClient,
  type RealtimeClientDeps,
  type RealtimeStatus,
} from "./client";
import { useAuthSession } from "../auth/session";
import { useTenantContext } from "../auth/tenant-context";

/** The value exposed by {@link useRealtime}: the live client and its status. */
export interface RealtimeContextValue {
  /** The mounted `Realtime_Client` for the active session/tenant. */
  client: RealtimeClient;
  /** The latest connection status (`"connected" | "reconnecting" | "closed"`). */
  status: RealtimeStatus;
}

const RealtimeContext = createContext<RealtimeContextValue | null>(null);

/** Props for {@link RealtimeProvider}. */
export interface RealtimeProviderProps {
  children: ReactNode;
  /**
   * An already-constructed client to use instead of building one (tests). When
   * provided, the provider does not connect or close it — the caller owns its
   * lifecycle.
   */
  client?: RealtimeClient;
  /** Resolves the per-channel AES-256 key for a received DM (Req 13.4, 13.5). */
  resolveDmKey?: RealtimeClientDeps["resolveDmKey"];
  /** Socket factory override; defaults to `globalThis.WebSocket`. */
  createWebSocket?: RealtimeClientDeps["createWebSocket"];
  /** Backoff before a reconnect attempt after a drop, in milliseconds. */
  reconnectDelayMs?: number;
  /** Endpoint override; defaults to the client's `/ws/chat` default. */
  url?: string;
  /** Open the connection on mount. Defaults to `true`. */
  autoConnect?: boolean;
}

/**
 * Mounts a {@link RealtimeClient} for descendants. Connects on mount, re-scopes
 * on every `Active_Tenant_Context`/epoch change (Req 5.6), and closes on
 * unmount (unless the client was injected).
 */
export function RealtimeProvider({
  children,
  client: injectedClient,
  resolveDmKey,
  createWebSocket,
  reconnectDelayMs,
  url,
  autoConnect = true,
}: RealtimeProviderProps): React.JSX.Element {
  const { session } = useAuthSession();
  const { activeTenantId, epoch } = useTenantContext();

  // Refs keep the client's dependency closures pointed at the live token/tenant
  // while the client instance itself stays stable across re-renders.
  const sessionRef = useRef(session);
  sessionRef.current = session;
  const tenantRef = useRef(activeTenantId);
  tenantRef.current = activeTenantId;
  const resolveDmKeyRef = useRef(resolveDmKey);
  resolveDmKeyRef.current = resolveDmKey;

  const client = useMemo(
    () =>
      injectedClient ??
      new RealtimeClient({
        getToken: () => sessionRef.current?.token ?? null,
        getTenantId: () => tenantRef.current,
        resolveDmKey: (env) => resolveDmKeyRef.current?.(env),
        createWebSocket,
        reconnectDelayMs,
        url,
      }),
    // The client is intentionally built once; live values are read via refs.
    // Only a swapped-in injected client should rebuild the context value.
    [injectedClient],
  );

  const [status, setStatus] = useState<RealtimeStatus>("closed");

  // Track connection status for consumers that read it from context.
  useEffect(() => {
    const onStatus = (next: RealtimeStatus) => setStatus(next);
    client.onStatus(onStatus);
    return () => client.offStatus(onStatus);
  }, [client]);

  // Open the connection on mount; close it on unmount when we own the client.
  useEffect(() => {
    if (autoConnect) {
      client.connect();
    }
    return () => {
      if (!injectedClient) {
        client.close();
      }
    };
  }, [client, autoConnect, injectedClient]);

  // Re-scope the subscription to the live tenant on every context/epoch change
  // (Req 5.6). `resubscribe` is a no-op when the tenant is unchanged.
  useEffect(() => {
    client.resubscribe();
  }, [client, activeTenantId, epoch]);

  const value = useMemo<RealtimeContextValue>(
    () => ({ client, status }),
    [client, status],
  );

  return createElement(RealtimeContext.Provider, { value }, children);
}

/**
 * Read the mounted {@link RealtimeContextValue}, or `null` when no
 * {@link RealtimeProvider} is an ancestor (panels may instead take an injected
 * client directly in tests).
 */
export function useRealtime(): RealtimeContextValue | null {
  return useContext(RealtimeContext);
}
