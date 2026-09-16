"use client";

/**
 * Active_Tenant_Context — owns the single tenant identifier the Web_App scopes
 * every request to, the resolved scope set for that tenant, and a monotonically
 * increasing request **epoch** that re-scopes all reads (Requirements 5.1, 5.2,
 * 5.4).
 *
 * The provider derives its initial state from the decoded {@link AuthSession}
 * (the `Auth_Session`, task 3.1): the initial active tenant is the JWT's
 * `active_tenant_context`, and `activeScopes` are the scopes of the matching
 * `Tenant_Mapping`.
 *
 * Two events advance the epoch:
 * - A **context switch** via {@link TenantContextValue.setActiveTenant} (the
 *   `Context_Switcher` selecting a different mapping) — Req 5.2, 5.4.
 * - A **session change** (the held token is superseded) — so a response
 *   attributed to a previous session can be discarded by the GraphQL_Client's
 *   epoch guard and never rendered as current (Req 1.7).
 *
 * The epoch itself is consumed downstream by the `GraphQL_Client` (task 4.2)
 * which stamps each request with the live epoch and drops a response whose
 * stamp no longer matches. `activeScopes` is consumed by the `Scope_Gated_Action`
 * wrapper (task 8.1) which re-evaluates whenever the scope set changes (Req 14.3).
 */

import {
  createContext,
  createElement,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";

import { useAuthSession, type AuthSession, type TenantMapping } from "./session";

/**
 * The value exposed by {@link useTenantContext}.
 *
 * `activeTenantId` is the only `tenantId` source for reads/writes (Req 5.5);
 * `activeScopes` mirror the active mapping's granted scopes (Req 14.3); `epoch`
 * advances on every context or session change (Req 1.7, 5.4).
 */
export interface TenantContextValue {
  activeTenantId: string;
  /** Scopes of the active `Tenant_Mapping`; empty when no mapping matches. */
  activeScopes: string[];
  /** Monotonically increasing counter, bumped on every context/session change. */
  epoch: number;
  /** Switch the active tenant to a known mapping's tenant id. */
  setActiveTenant(tenantId: string): void;
}

/** Resolve the scopes of the mapping whose `tenantId` matches, else `[]`. */
function resolveScopes(mappings: readonly TenantMapping[], tenantId: string): string[] {
  const match = mappings.find((mapping) => mapping.tenantId === tenantId);
  return match ? match.scopes : [];
}

/**
 * Pick the initial active tenant id for a session: prefer the JWT's
 * `active_tenant_context` when it names a real mapping, otherwise fall back to
 * the first mapping (so the Context_Switcher always has a valid selection), and
 * finally to the raw `active_tenant_context` value when there are no mappings.
 */
function pickInitialTenant(session: AuthSession | null): string {
  if (session === null) {
    return "";
  }
  const { tenantMappings, activeTenantContext } = session;
  if (tenantMappings.some((mapping) => mapping.tenantId === activeTenantContext)) {
    return activeTenantContext;
  }
  return tenantMappings[0]?.tenantId ?? activeTenantContext;
}

const DEFAULT_VALUE: TenantContextValue = {
  activeTenantId: "",
  activeScopes: [],
  epoch: 0,
  setActiveTenant: () => {},
};

const TenantContext = createContext<TenantContextValue>(DEFAULT_VALUE);

/**
 * Owns the active tenant + scopes + request epoch and exposes them to
 * descendants. Must be mounted inside an `AuthSessionProvider` so it can derive
 * its mappings from the decoded session.
 */
export function TenantContextProvider({ children }: { children: ReactNode }): React.JSX.Element {
  const { session } = useAuthSession();
  const mappings = session?.tenantMappings ?? [];

  const [activeTenantId, setActiveTenantId] = useState<string>(() => pickInitialTenant(session));
  const [epoch, setEpoch] = useState<number>(0);

  // The context can change when canonical tenant discovery overlays mappings
  // onto an already-held token, so track the complete session context rather
  // than only the bearer token.
  const sessionKey = session
    ? JSON.stringify([session.token, session.activeTenantContext, session.tenantMappings])
    : null;
  const lastSessionKeyRef = useRef<string | null>(sessionKey);

  useEffect(() => {
    if (sessionKey !== lastSessionKeyRef.current) {
      lastSessionKeyRef.current = sessionKey;
      setActiveTenantId(pickInitialTenant(session));
      setEpoch((previous) => previous + 1);
    }
  }, [session, sessionKey]);

  const setActiveTenant = useCallback(
    (tenantId: string) => {
      // No-op when re-selecting the current tenant or selecting an unknown one
      // (the Context_Switcher only offers known mappings; this is defensive).
      if (tenantId === activeTenantId) {
        return;
      }
      if (!mappings.some((mapping) => mapping.tenantId === tenantId)) {
        return;
      }
      setActiveTenantId(tenantId);
      setEpoch((previous) => previous + 1);
    },
    [activeTenantId, mappings],
  );

  const activeScopes = useMemo(
    () => resolveScopes(mappings, activeTenantId),
    [mappings, activeTenantId],
  );

  const value = useMemo<TenantContextValue>(
    () => ({ activeTenantId, activeScopes, epoch, setActiveTenant }),
    [activeTenantId, activeScopes, epoch, setActiveTenant],
  );

  return createElement(TenantContext.Provider, { value }, children);
}

/**
 * Read the {@link TenantContextValue}: the active tenant id, its resolved
 * scopes, the live request epoch, and the `setActiveTenant` switch action.
 */
export function useTenantContext(): TenantContextValue {
  return useContext(TenantContext);
}
