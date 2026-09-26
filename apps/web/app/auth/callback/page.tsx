"use client";

import { useEffect, useRef, useState } from "react";
import { useRouter } from "next/navigation";

import {
  AUTH_PKCE_VERIFIER_STORAGE_KEY,
  AUTH_STATE_STORAGE_KEY,
  canonicalAuthClient,
  canonicalAuthAudience,
  storeCanonicalTokens,
} from "@/lib/auth/canonical";
import { parseCallbackParams } from "@/lib/auth/oidc";

export default function AuthCallbackPage(): React.JSX.Element {
  const router = useRouter();
  const [error, setError] = useState<string | null>(null);
  const exchangeStarted = useRef(false);

  useEffect(() => {
    // Next development mode mounts effects twice. Authorization codes are
    // single-use, so only allow one exchange per callback page instance.
    if (exchangeStarted.current) {
      return;
    }
    exchangeStarted.current = true;
    let active = true;

    async function exchange(): Promise<void> {
      const params = new URLSearchParams(window.location.search);
      const providerError = params.get("error");
      if (providerError !== null) {
        throw new Error(params.get("error_description") ?? providerError);
      }

      const { code, state } = parseCallbackParams(window.location.href);
      const expectedState = sessionStorage.getItem(AUTH_STATE_STORAGE_KEY);
      const verifier = sessionStorage.getItem(AUTH_PKCE_VERIFIER_STORAGE_KEY);
      if (state === undefined || state !== expectedState || verifier === null) {
        throw new Error("Invalid or expired sign-in callback");
      }

      const tokens = await canonicalAuthClient().exchangeCode({
        code,
        codeVerifier: verifier,
        resource: canonicalAuthAudience() ?? undefined,
      });
      storeCanonicalTokens(tokens);
      sessionStorage.removeItem(AUTH_STATE_STORAGE_KEY);
      sessionStorage.removeItem(AUTH_PKCE_VERIFIER_STORAGE_KEY);
      router.replace("/ledger");
    }

    void exchange().catch((cause: unknown) => {
      if (active) {
        setError(cause instanceof Error ? cause.message : "Sign-in failed");
      }
    });

    return () => {
      active = false;
    };
  }, [router]);

  if (error !== null) {
    return (
      <main className="flex min-h-screen items-center justify-center bg-bg p-6">
        <section className="w-full max-w-md space-y-3 rounded-lg border border-border bg-surface p-8">
          <h1 className="text-xl font-semibold text-ink">Sign-in failed</h1>
          <p className="text-sm text-muted">{error}</p>
          <a className="text-sm font-medium text-accent" href="/ledger">
            Return to LedgerMind
          </a>
        </section>
      </main>
    );
  }

  return (
    <main className="flex min-h-screen items-center justify-center bg-bg p-6">
      <p className="text-sm text-muted">Completing secure sign-in...</p>
    </main>
  );
}
