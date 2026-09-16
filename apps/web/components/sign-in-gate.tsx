"use client";

/**
 * Sign_In_Gate — the only unauthenticated state of the dashboard.
 *
 * Sign-in happens exclusively through the canonical external BeyonDigital Auth
 * service (PKCE S256), configured entirely through environment variables:
 *
 *   NEXT_PUBLIC_AUTH_ISSUER_URL   — the auth service base URL
 *   NEXT_PUBLIC_AUTH_CLIENT_ID    — the registered public client id
 *   NEXT_PUBLIC_AUTH_AUDIENCE     — the LedgerMind resource identifier
 *
 * There is no token pasting, no local dev-issuer path, and no env-injected
 * token: tokens are minted by the canonical issuer and stored only by the
 * `/auth/callback` route, which hands control back to the provider stack.
 */

import { useCallback, useState } from "react";

import { beginCanonicalSignIn, canonicalAuthConfigured } from "../lib/auth/canonical";

export function SignInGate(): React.JSX.Element {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const configured = canonicalAuthConfigured();

  const signIn = useCallback(() => {
    setBusy(true);
    setError(null);
    void beginCanonicalSignIn().catch((cause: unknown) => {
      setBusy(false);
      setError(cause instanceof Error ? cause.message : "Sign-in failed");
    });
  }, []);

  return (
    <div className="flex min-h-screen items-center justify-center bg-bg p-6">
      <div className="w-full max-w-md space-y-5 rounded-lg border border-border bg-surface p-8 shadow-sm">
        <header className="space-y-1">
          <h1 className="text-xl font-semibold text-ink">Sign in to LedgerMind</h1>
          <p className="text-sm text-muted">
            Authentication is handled by the BeyonDigital Auth service. You will be redirected to
            sign in and returned here; LedgerMind resolves your tenant access on the server.
          </p>
        </header>

        {configured ? (
          <button
            type="button"
            onClick={signIn}
            disabled={busy}
            className="w-full rounded-md bg-accent px-4 py-2 text-sm font-medium text-white hover:opacity-90 disabled:opacity-50"
          >
            {busy ? "Redirecting…" : "Sign in"}
          </button>
        ) : (
          <div className="space-y-2 rounded-md border border-warn bg-bg p-3">
            <p className="text-sm font-medium text-ink">Authentication is not configured</p>
            <p className="text-xs text-muted">
              Set the canonical auth client environment variables:
            </p>
            <ul className="list-inside list-disc font-mono text-xs text-muted">
              <li>NEXT_PUBLIC_AUTH_ISSUER_URL</li>
              <li>NEXT_PUBLIC_AUTH_CLIENT_ID</li>
              <li>NEXT_PUBLIC_AUTH_AUDIENCE</li>
            </ul>
          </div>
        )}

        {error !== null && <p className="text-xs text-danger">{error}</p>}
      </div>
    </div>
  );
}
