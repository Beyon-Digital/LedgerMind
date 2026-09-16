"use client";

/**
 * Dashboard provider stack (skeleton) + the urql GraphQLProvider.
 *
 * The authenticated dashboard composes a fixed provider stack
 * (outermost → innermost):
 *
 *   AuthSessionProvider
 *     → TenantContextProvider
 *       → GraphQLProvider (urql)
 *         → OverlayProvider
 *           → CommandPaletteProvider
 *
 * The order is load-bearing: tenant context depends on the decoded session,
 * the GraphQL client depends on both (to attach the bearer + `tenantId` and
 * epoch-guard responses), and the command palette / overlays sit at the top of
 * the view tree so they are reachable from every view (Requirement 6.6).
 *
 * NOTE: the design diagram lists `CommandPalette → Overlay`, but the palette's
 * initiate-journal-entry command calls `useOverlays().openSlideover`
 * (Requirement 6.3), which requires an `OverlayProvider` **ancestor**. The
 * working order is therefore `OverlayProvider → CommandPaletteProvider`; the
 * palette still renders its own overlay above the Slideover (Requirement 6.6).
 *
 * Each provider is introduced by its own task:
 *   - AuthSessionProvider    — task 3.1
 *   - TenantContextProvider  — task 3.2
 *   - GraphQLProvider (urql) — task 4.2 (this file)
 *   - OverlayProvider        — task 8.2
 *   - CommandPaletteProvider — task 8.3 (this file)
 *
 * Task 16.1 wires the full composed stack (with the session/tenant/GraphQL
 * layers, which need a live token) into `(dashboard)/layout.tsx` around the
 * reused DashboardLayout. Until then {@link Providers} composes the
 * token-independent top of the stack — `OverlayProvider →
 * CommandPaletteProvider` — so overlays and the palette are mounted above the
 * views, while {@link GraphQLProvider} is the ready-to-compose urql layer.
 */

import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Provider as UrqlProvider } from "urql";

import { CommandPaletteProvider } from "../../components/command-palette";
import { JournalEntryForm } from "../../components/journal-entry-form";
import { OverlayProvider } from "../../components/overlay-provider";
import { SignInGate } from "../../components/sign-in-gate";
import { AuthSessionProvider, useAuthSession } from "../../lib/auth/session";
import { TenantContextProvider, useTenantContext } from "../../lib/auth/tenant-context";
import { createGraphQLClient } from "../../lib/graphql/client";
import {
  AUTH_TOKEN_STORAGE_KEY,
  canonicalAuthConfigured,
  fetchCanonicalTenantMappings,
  readTokenExpiry,
  refreshCanonicalSession,
  signOutCanonical,
  type CanonicalTenantMapping,
} from "../../lib/auth/canonical";

/** Renew the access token this long before its `exp` claim elapses. */
const TOKEN_RENEW_LEAD_MS = 60_000;

/**
 * Read the bearer token minted by the canonical sign-in flow. The only way a
 * token reaches this provider is the external auth service redirect — the PKCE
 * callback (app/auth/callback) stores it; there is no manual token entry and
 * no env-var token injection.
 *
 * Returns `null` when no canonical session is held, which drives the
 * unauthenticated state (Req 1.3).
 */
function readStoredToken(): string | null {
  if (typeof window === "undefined") {
    return null;
  }
  try {
    const stored = window.localStorage.getItem(AUTH_TOKEN_STORAGE_KEY);
    return stored !== null && stored.length > 0 ? stored : null;
  } catch {
    // Accessing localStorage can throw in restricted contexts; treat as no token.
    return null;
  }
}

/**
 * Mounts the urql `Provider` with a {@link createGraphQLClient} instance wired
 * to the live `Auth_Session` and `Active_Tenant_Context`.
 *
 * The client instance is created once (stable for the provider's lifetime) but
 * its dependency closures read through refs, so every request always reflects
 * the **current** bearer, tenant id, and epoch without tearing down the client
 * on each session/context change. This is what lets the epoch guard compare a
 * request's send-time epoch against the live epoch at receipt (Req 1.7, 5.3).
 *
 * @param onUnauthenticated Called when a `401`-class Authentication_Error is
 *   received, so the host (task 16.1) can transition to the unauthenticated
 *   state and prompt re-authentication (Req 1.3).
 */
export function GraphQLProvider({
  onUnauthenticated,
  children,
}: {
  onUnauthenticated?: () => void;
  children: ReactNode;
}): React.JSX.Element {
  const { session } = useAuthSession();
  const { activeTenantId, epoch } = useTenantContext();

  // Refs keep the client closures pointed at the live values while the client
  // instance itself stays stable across re-renders.
  const sessionRef = useRef(session);
  sessionRef.current = session;
  const tenantRef = useRef(activeTenantId);
  tenantRef.current = activeTenantId;
  const epochRef = useRef(epoch);
  epochRef.current = epoch;
  const onAuthRef = useRef(onUnauthenticated);
  onAuthRef.current = onUnauthenticated;

  const client = useMemo(
    () =>
      createGraphQLClient({
        getToken: () => sessionRef.current?.token ?? null,
        getTenantId: () => tenantRef.current,
        getEpoch: () => epochRef.current,
        onAuthError: () => onAuthRef.current?.(),
        attachTenantHeader: canonicalAuthConfigured(),
      }),
    [],
  );

  return <UrqlProvider value={client}>{children}</UrqlProvider>;
}

export function Providers({ children }: { children: React.ReactNode }): React.JSX.Element {
  // Compose the token-independent top of the stack now (Overlay → Command
  // Palette) so overlays and the palette are mounted above every view
  // (Requirement 6.6). The session/tenant/GraphQL layers are added by
  // {@link DashboardProviders}, which wraps this with the token-bearing layers.
  return (
    <OverlayProvider>
      <CommandPaletteProvider renderJournalEntryForm={() => <JournalEntryForm />}>
        {children}
      </CommandPaletteProvider>
    </OverlayProvider>
  );
}

/**
 * The full authenticated-dashboard provider stack (task 16.1).
 *
 * Composes, outermost → innermost:
 *
 *   AuthSessionProvider          ← holds the canonical bearer token (Req 1.3, 5.1)
 *     → TenantContextProvider    ← active tenant + scopes + request epoch (Req 5)
 *       → GraphQLProvider (urql) ← attaches bearer + tenantId, epoch-guards (Req 1)
 *         → OverlayProvider      ← Slideover / Confirmation_Modal manager (Req 7)
 *           → CommandPaletteProvider  ← Cmd/Ctrl+K, reachable everywhere (Req 6.6)
 *
 * The order is load-bearing: tenant context depends on the decoded session; the
 * GraphQL client depends on both (bearer + `tenantId` + epoch); overlays and the
 * palette sit above the views so they are reachable from every view. Note the
 * design diagram lists `CommandPalette → Overlay`, but the palette's
 * initiate-journal-entry command calls `useOverlays().openSlideover` (Req 6.3),
 * which requires an `OverlayProvider` ancestor — hence Overlay is the outer of
 * the two (the palette still renders its own overlay above the Slideover, Req 6.6).
 *
 * The real {@link JournalEntryForm} is injected into the palette here so the
 * initiate-journal-entry command opens the actual form rather than a placeholder,
 * leaving no component orphaned.
 *
 * The bearer token comes from the canonical PKCE callback (see
 * {@link readStoredToken}). A `401` — or an expiry that can no longer be
 * renewed — clears the session, returning to the sign-in gate (Req 1.3).
 */
export function DashboardProviders({ children }: { children: React.ReactNode }): React.JSX.Element {
  // Seed from the canonical session. On the server this returns null (storage
  // is client-only); the effect below re-reads after hydration so a token
  // stored by the PKCE callback is picked up without a full reload.
  const [token, setToken] = useState<string | null>(() => readStoredToken());
  const [canonicalTenants, setCanonicalTenants] = useState<{
    mappings: CanonicalTenantMapping[];
    active: string;
  } | null>(null);

  useEffect(() => {
    const injected = readStoredToken();
    setToken((current) => (current === injected ? current : injected));
  }, []);

  useEffect(() => {
    if (!token || !canonicalAuthConfigured()) {
      setCanonicalTenants(null);
      return;
    }
    let cancelled = false;
    void fetchCanonicalTenantMappings(token)
      .then((result) => {
        if (!cancelled) {
          setCanonicalTenants({
            mappings: result.tenant_mappings,
            active: result.active_tenant_context,
          });
        }
      })
      .catch(() => {
        if (!cancelled) setCanonicalTenants({ mappings: [], active: "" });
      });
    return () => {
      cancelled = true;
    };
  }, [token]);

  // Ending a session clears every stored credential (bearer, refresh token,
  // and any in-flight PKCE state) so a reload stays signed out (Req 1.3).
  const clearSession = useCallback(() => {
    signOutCanonical();
    setToken(null);
  }, []);

  // Silent renewal: shortly before the access token's `exp`, exchange the
  // refresh token for a new session without re-prompting. An expired token
  // with no usable refresh token drops to the sign-in gate; an undecodable
  // token defers to the server's 401 path instead of guessing client-side.
  useEffect(() => {
    if (token === null || !canonicalAuthConfigured()) {
      return;
    }
    const expiresAtMs = readTokenExpiry(token);
    if (expiresAtMs === null) {
      return;
    }
    const delayMs = Math.max(0, expiresAtMs - Date.now() - TOKEN_RENEW_LEAD_MS);
    const timer = window.setTimeout(() => {
      refreshCanonicalSession()
        .then((renewed) => setToken(renewed))
        .catch(() => clearSession());
    }, delayMs);
    return () => window.clearTimeout(timer);
  }, [clearSession, token]);

  // No session → render the sign-in gate instead of the dashboard. This fills
  // the login seam: without it every authenticated screen renders its empty
  // state forever, because nothing can attach a bearer to GraphQL/WS traffic.
  const [gateChecked, setGateChecked] = useState(false);
  useEffect(() => {
    // Re-check once after hydration; localStorage is only readable here.
    setGateChecked(true);
  }, []);
  const showGate =
    !gateChecked && token === null
      ? false // SSR pass: render children shell to avoid hydration mismatch.
      : token === null;

  if (showGate) {
    return <SignInGate />;
  }

  return (
    <AuthSessionProvider
      token={token}
      tenantMappingsOverride={canonicalTenants?.mappings.map((mapping) => ({
        tenantId: mapping.tenant_id,
        label: mapping.label,
        scopes: mapping.scopes,
      }))}
      activeTenantContextOverride={canonicalTenants?.active}
    >
      <TenantContextProvider>
        <GraphQLProvider onUnauthenticated={clearSession}>
          <OverlayProvider>
            <CommandPaletteProvider renderJournalEntryForm={() => <JournalEntryForm />}>
              {children}
            </CommandPaletteProvider>
          </OverlayProvider>
        </GraphQLProvider>
      </TenantContextProvider>
    </AuthSessionProvider>
  );
}
