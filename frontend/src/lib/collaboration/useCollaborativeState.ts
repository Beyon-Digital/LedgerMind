import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { createCollaborationProvider } from "@/lib/collaboration/yjs-provider";
import { useAuthStore } from "@/lib/stores/auth-store";

export function useCollaborativeState<T extends object>(roomId: string, initialState: T, enabled = true) {
  const user = useAuthStore((state) => state.user);
  const initialStateRef = useRef(initialState);
  const providerRef = useRef<ReturnType<typeof createCollaborationProvider> | null>(null);
  const lastSerialized = useRef<string>(JSON.stringify(initialStateRef.current));
  const [state, setState] = useState<T>(initialStateRef.current);
  const [connection, setConnection] = useState({ status: "disabled", presence: 1 });

  useEffect(() => {
    if (!enabled) return;
    const provider = createCollaborationProvider();
    providerRef.current = provider;
    provider.connect(roomId);
    provider.setUser(user?.name ?? user?.email ?? "LedgerMind User");
    const unsubscribeState = provider.subscribe((nextState) => {
      const serialized = JSON.stringify(nextState);
      if (!serialized || serialized === lastSerialized.current) return;
      lastSerialized.current = serialized;
      setState((nextState as T) ?? initialStateRef.current);
    });
    const unsubscribeMeta = provider.subscribeMeta(setConnection);
    const existingState = provider.getState();
    if (Object.keys(existingState).length === 0) {
      provider.setState(initialStateRef.current as Record<string, unknown>);
    } else {
      const serialized = JSON.stringify(existingState);
      lastSerialized.current = serialized;
      setState(existingState as T);
    }
    return () => {
      unsubscribeState();
      unsubscribeMeta();
      provider.disconnect();
      providerRef.current = null;
    };
  }, [enabled, roomId, user?.email, user?.name]);

  const updateState = useCallback((updater: T | ((prev: T) => T)) => {
    setState((prev) => {
      const next = typeof updater === "function" ? (updater as (prev: T) => T)(prev) : updater;
      const serialized = JSON.stringify(next);
      lastSerialized.current = serialized;
      providerRef.current?.setState(next as Record<string, unknown>);
      return next;
    });
  }, []);

  return useMemo(() => ({ state, setState: updateState, connection }), [connection, state, updateState]);
}
