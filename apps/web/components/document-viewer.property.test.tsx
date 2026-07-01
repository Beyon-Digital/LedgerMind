import { cleanup, render, waitFor } from "@testing-library/react";
import fc from "fast-check";
import { type Client, Provider as UrqlProvider } from "urql";
import { describe, expect, it } from "vitest";

import {
  isExpired,
  useDocumentViewer,
  type UseDocumentViewerOptions,
} from "./document-viewer";
import { OverlayProvider } from "./overlay-provider";
import { AuthSessionProvider } from "../lib/auth/session";
import { TenantContextProvider } from "../lib/auth/tenant-context";

/**
 * Property-based test for Property 13 of the web-application spec.
 *
 * # Feature: web-application, Property 13: An expired SAS_URL forces a fresh fetch before loading
 *
 * *For any* cached `SAS_URL` whose `expiresAt` is at or before the current time,
 * the `Document_Viewer` requests a fresh `SAS_URL` via `getPrivateDocumentUrl`
 * before attempting to load the document.
 *
 * **Validates: Requirements 11.3**
 *
 * Strategy: with a faked clock, drive `useDocumentViewer.openDocument` twice.
 * The first open (empty cache) fetches URL #1 and caches its `expiresAt`. The
 * clock is then advanced to a `now` that is *at or after* that `expiresAt` — the
 * generated boundary case (`delta = 0`) exercises the exact `now === expiresAt`
 * edge required by Req 11.3. The second open must therefore issue a *fresh*
 * `getPrivateDocumentUrl` (fetch count increments) and load the fresh URL #2
 * verbatim, never replaying the stale URL #1. `isExpired` is asserted directly
 * on the cached `expiresAt`/`now` pair to confirm the scenario truly models an
 * expired SAS_URL.
 */

/** URL-safe base64 (no padding), mirroring a JWT segment. */
function base64Url(input: string): string {
  return Buffer.from(input, "utf-8")
    .toString("base64")
    .replace(/\+/g, "-")
    .replace(/\//g, "_")
    .replace(/=+$/, "");
}

/** A minimal token with an active tenant context. */
function makeToken(): string {
  const header = base64Url(JSON.stringify({ alg: "HS256", typ: "JWT" }));
  const payload = base64Url(
    JSON.stringify({
      active_tenant_context: "tenant-a",
      tenant_mappings: [{ tenant_id: "tenant-a", label: "Acme", scopes: [] }],
    }),
  );
  return `${header}.${payload}.sig`;
}

/** A fake urql `Client` that returns queued query outcomes and counts calls. */
function makeClient(outcomes: Array<{ data?: unknown; error?: unknown }>): {
  client: Client;
  calls: () => number;
} {
  let index = 0;
  const client = {
    query: () => {
      const outcome = outcomes[Math.min(index, outcomes.length - 1)] ?? {};
      index += 1;
      return { toPromise: async () => outcome };
    },
  } as unknown as Client;
  return { client, calls: () => index };
}

/** A secure-url payload wrapper for the `getPrivateDocumentUrl` query. */
function secureUrl(authorizedUrl: string, expiresAt: string) {
  return {
    data: {
      getPrivateDocumentUrl: {
        documentId: "doc-1",
        authorizedUrl,
        expiresAt,
      },
    },
  };
}

/** A harness exposing `openDocument("doc-1")` via a button click. */
function Harness({
  options,
}: {
  options?: UseDocumentViewerOptions;
}): React.JSX.Element {
  const { openDocument } = useDocumentViewer(options);
  return (
    <button type="button" onClick={() => void openDocument("doc-1")}>
      open
    </button>
  );
}

function renderHarness(
  client: Client,
  options?: UseDocumentViewerOptions,
): ReturnType<typeof render> {
  return render(
    <UrqlProvider value={client}>
      <AuthSessionProvider token={makeToken()}>
        <TenantContextProvider>
          <OverlayProvider>
            <Harness options={options} />
          </OverlayProvider>
        </TenantContextProvider>
      </AuthSessionProvider>
    </UrqlProvider>,
  );
}

/** The rendered document-frame iframe `src`, or `null` if not loaded. */
function loadedUrl(): string | null {
  const frame = document.querySelector(
    '[data-document-viewer="frame"] iframe',
  );
  return frame?.getAttribute("src") ?? null;
}

// One year in milliseconds; bounds the generated SAS lifetime and clock skew.
const YEAR_MS = 365 * 24 * 60 * 60 * 1000;

const scenarioArb = fc
  .record({
    // Wall-clock at the first open, kept well inside the JS Date range so the
    // derived `expiresAt` and second-open clock remain representable ISO dates.
    t0: fc.integer({
      min: Date.parse("2001-01-01T00:00:00.000Z"),
      max: Date.parse("2098-01-01T00:00:00.000Z"),
    }),
    // The cached SAS lifetime; `0` yields an already-at-expiry URL.
    lifetimeMs: fc.integer({ min: 0, max: YEAR_MS }),
    // How far past expiry the second open occurs; `0` is the `now === expiresAt`
    // boundary that Req 11.3 ("reaches or passes") must treat as expired.
    deltaMs: fc.integer({ min: 0, max: YEAR_MS }),
    // Distinct signatures so URL #1 and URL #2 are never confusable.
    firstSig: fc.uuid(),
    secondSig: fc.uuid(),
  })
  .filter((s) => s.firstSig !== s.secondSig);

describe("# Feature: web-application, Property 13: An expired SAS_URL forces a fresh fetch before loading", () => {
  it("refetches a fresh SAS_URL before loading whenever the cached expiresAt is at or before now", async () => {
    await fc.assert(
      fc.asyncProperty(scenarioArb, async (scenario) => {
        const { t0, lifetimeMs, deltaMs, firstSig, secondSig } = scenario;

        const cachedExpiresAt = new Date(t0 + lifetimeMs).toISOString();
        const secondNow = t0 + lifetimeMs + deltaMs;

        // Precondition sanity: the cached URL is genuinely expired at secondNow,
        // including the exact `now === expiresAt` boundary (Req 11.3).
        expect(isExpired(cachedExpiresAt, secondNow)).toBe(true);

        const firstUrl = `https://sas.example/doc-1?sig=${firstSig}`;
        const secondUrl = `https://sas.example/doc-1?sig=${secondSig}`;

        const { client, calls } = makeClient([
          secureUrl(firstUrl, cachedExpiresAt),
          // The fresh URL carries a far-future expiry so it loads unconditionally.
          secureUrl(secondUrl, "2999-01-01T00:00:00.000Z"),
        ]);

        let currentNow = t0;
        const { unmount } = renderHarness(client, { now: () => currentNow });

        try {
          const button = document.querySelector("button");
          expect(button).not.toBeNull();

          // First open: empty cache → a single fetch primes it and loads URL #1.
          button!.click();
          await waitFor(() => expect(loadedUrl()).toBe(firstUrl));
          expect(calls()).toBe(1);

          // Advance the clock so the cached SAS_URL is expired, then reopen.
          currentNow = secondNow;
          button!.click();

          // A fresh getPrivateDocumentUrl must be issued before any load, and
          // the loaded URL must be the fresh one — never the stale URL #1.
          await waitFor(() => expect(loadedUrl()).toBe(secondUrl));
          expect(calls()).toBe(2);
        } finally {
          unmount();
          cleanup();
        }
      }),
      { numRuns: 100 },
    );
  }, 60_000);
});
