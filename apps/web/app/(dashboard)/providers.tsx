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

import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Provider as UrqlProvider } from "urql";

import { CommandPaletteProvider } from "../../components/command-palette";
import { JournalEntryForm } from "../../components/journal-entry-form";
import { OverlayProvider } from "../../components/overlay-provider";
import { AuthSessionProvider, useAuthSession } from "../../lib/auth/session";
import { TenantContextProvider, useTenantContext } from "../../lib/auth/tenant-context";
import { createGraphQLClient } from "../../lib/graphql/client";

/**
 * The `localStorage` key an external login/identity mechanism writes the bearer
 * JWT to. Reading it here is the single, clearly-marked seam where the
 * (out-of-scope) login flow injects the token.
 */
const AUTH_TOKEN_STORAGE_KEY = "finops.authToken";

/**
 * Read the bearer JWT from an injectable source.
 *
 * ────────────────────────────────────────────────────────────────────────────
 * TOKEN INJECTION POINT (wire login here)
 * ────────────────────────────────────────────────────────────────────────────
 * Building a login / identity provider is **out of scope** for this spec (see
 * requirements, "Decisions confirmed during clarification" #2): the Web_App is
 * *assumed* to obtain a signed JWT (carrying `tenant_mappings` +
 * `active_tenant_context`) from an external mechanism. This spec only holds,
 * attaches, and handles the token.
 *
 * Until a real login is wired, the token is sourced, in order, from:
 *   1. `NEXT_PUBLIC_AUTH_TOKEN` — a build/runtime public env var (useful for
 *      local dev and previews); then
 *   2. `localStorage["finops.authToken"]` — where an external login flow (or a
 *      developer) can drop a token at runtime.
 *
 * Returns `null` when no token is available, which drives the unauthenticated
 * state (Req 1.3). Replace this function's body with the real session source
 * when login is implemented; nothing else in the provider stack needs to change.
 */
function readInjectedToken(): string | null {
  const fromEnv = process.env.NEXT_PUBLIC_AUTH_TOKEN;
  if (typeof fromEnv === "string" && fromEnv.length > 0) {
    return fromEnv;
  }
  if (typeof window !== "undefined") {
    try {
      const stored = window.localStorage.getItem(AUTH_TOKEN_STORAGE_KEY);
      if (stored !== null && stored.length > 0) {
        return stored;
      }
    } catch {
      // Accessing localStorage can throw in restricted contexts; treat as no token.
    }
  }
  return null;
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
 *   AuthSessionProvider          ← holds the injected bearer JWT (Req 1.3, 5.1)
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
 * The bearer JWT comes from {@link readInjectedToken} (the login seam). A `401`
 * clears the held token, transitioning the app to the unauthenticated state
 * (Req 1.3).
 */
export function DashboardProviders({
  children,
}: {
  children: React.ReactNode;
}): React.JSX.Element {
  // Seed from the token source. On the server this reads the env var only
  // (localStorage is client-only); the effect below re-reads on the client after
  // hydration so a token dropped in localStorage by the external login flow is
  // picked up without a full reload.
  const [token, setToken] = useState<string | null>(() => readInjectedToken());

  useEffect(() => {
    const injected = readInjectedToken();
    setToken((current) => (current === injected ? current : injected));
  }, []);

  return (
    <AuthSessionProvider token={token}>
      <TenantContextProvider>
        <GraphQLProvider onUnauthenticated={() => setToken(null)}>
          <OverlayProvider>
            <CommandPaletteProvider
              renderJournalEntryForm={() => <JournalEntryForm />}
            >
              {children}
            </CommandPaletteProvider>
          </OverlayProvider>
        </GraphQLProvider>
      </TenantContextProvider>
    </AuthSessionProvider>
  );
}
