import { afterEach, describe, expect, it, vi } from "vitest";

import { createGraphQLClient, type GraphQLClientDeps } from "./client";
import { getAccountBalances } from "./operations";

/**
 * EXAMPLE test for the GraphQL_Client's `401`/`403` handling (task 4.5).
 *
 * These two concrete examples pin the observable behavior the design promises
 * at the transport boundary (design Component 4, Error Handling):
 *
 * - A `401`-class Authentication_Error transitions the app to the
 *   unauthenticated state: the result classifies as `authentication` and the
 *   client fires `onAuthError()` so the provider can prompt re-authentication
 *   (Req 1.3).
 * - A `403`-class Authorization_Error surfaces an inline access-denied state:
 *   the result classifies as `authorization`, the client does NOT fire
 *   `onAuthError()` (the session stays valid), and the failure flows back to the
 *   caller so the current view can render access-denied while retaining itself
 *   without crashing (Req 1.4).
 *
 * The client is exercised end-to-end through a stubbed global `fetch`. A non-2xx
 * status returns a non-GraphQL body so urql surfaces it as a network-tier error
 * carrying the HTTP status — exactly how a real `401`/`403` reaches the client.
 * The universal coverage of bearer/tenant/epoch lives in Properties 1 and 7.
 */

interface Harness {
  deps: GraphQLClientDeps;
  authErrors: number;
}

/**
 * Install a stubbed `globalThis.fetch` resolving to the given HTTP `status`. For
 * a non-2xx status it returns a non-GraphQL JSON body, which urql reports as a
 * network-tier error whose attached `response.status` is how the operation
 * layer classifies the `401`/`403`.
 */
function installFetch(status: number): void {
  vi.stubGlobal(
    "fetch",
    vi.fn(async () => {
      const body =
        status >= 200 && status < 300
          ? JSON.stringify({ data: { getAccountBalances: [] } })
          : JSON.stringify({ message: "error" });
      return new Response(body, {
        status,
        headers: { "Content-Type": "application/json" },
      });
    }),
  );
}

function makeHarness(): Harness {
  const harness: Harness = {
    authErrors: 0,
    deps: {
      getToken: () => "tok-1",
      getTenantId: () => "tenant-a",
      getEpoch: () => 0,
      onAuthError: () => {
        harness.authErrors += 1;
      },
    },
  };
  return harness;
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("GraphQL_Client — 401/403 handling (EXAMPLE)", () => {
  it("a 401 classifies as authentication and transitions to the unauthenticated state (Req 1.3)", async () => {
    const harness = makeHarness();
    installFetch(401);

    const client = createGraphQLClient({ ...harness.deps, url: "/graphql" });
    const result = await getAccountBalances(client);

    // The operation fails and is classified as an Authentication_Error.
    expect(result.ok).toBe(false);
    if (!result.ok) {
      expect(result.kind).toBe("authentication");
    }
    // The client drives the unauthenticated state by invoking onAuthError once.
    expect(harness.authErrors).toBe(1);
  });

  it("a 403 classifies as authorization, retains the view, and does NOT trigger re-auth (Req 1.4)", async () => {
    const harness = makeHarness();
    installFetch(403);

    const client = createGraphQLClient({ ...harness.deps, url: "/graphql" });

    // The operation resolves (no throw) so the calling view never crashes; it
    // simply receives a classified failure to render inline access-denied.
    const result = await getAccountBalances(client);

    expect(result.ok).toBe(false);
    if (!result.ok) {
      // The view can switch on kind === "authorization" to show access-denied
      // for the attempted operation while retaining the current view.
      expect(result.kind).toBe("authorization");
      expect(typeof result.message).toBe("string");
    }
    // A 403 leaves the session valid — the unauthenticated state is NOT entered.
    expect(harness.authErrors).toBe(0);
  });
});
