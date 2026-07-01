import fc from "fast-check";
import { afterEach, describe, expect, it, vi } from "vitest";

import { createGraphQLClient, type GraphQLClientDeps } from "./client";
import { getAccountBalances } from "./operations";

/**
 * # Feature: web-application, Property 7: Superseded session/context responses
 * are never rendered
 *
 * **Validates: Requirements 1.7, 5.3**
 *
 * *For any* interleaving of in-flight requests with a session change or context
 * switch, a response whose request epoch differs from the live epoch is
 * discarded (substituted with a superseded network-tier error, never returned
 * as current data); a response whose request epoch still matches the live epoch
 * is delivered.
 *
 * Mechanism under test: `createGraphQLClient` stamps each outbound operation
 * with `getEpoch()` at send time and, on the way back, drops the result when
 * the stamped epoch no longer equals the live `getEpoch()`. A session change
 * (new token) or a context switch (new tenant) is exactly what bumps the live
 * epoch, so the discard is keyed on the epoch regardless of which caused it.
 *
 * The client is exercised end-to-end through a stubbed global `fetch` (the same
 * harness shape as `client.test.ts`): each scenario issues a sequence of
 * requests and, for each, the live epoch may or may not advance *while the
 * request is in flight* (modelled by mutating state inside the fetch stub,
 * before it resolves). Each request's `tenantId` is made unique so urql's
 * document cache never short-circuits a later identical query — every request
 * reaches the epoch guard.
 */

/** The live state the client reads through its dependency accessors. */
interface MutableState {
  token: string | null;
  tenantId: string;
  epoch: number;
}

/** One in-flight request and how the world changes underneath it. */
interface Step {
  /** How far the live epoch advances while this request is in flight (0 = none). */
  advance: number;
  /** Whether the advance models a session change or a context switch. */
  cause: "session" | "context";
}

const scenarioArb: fc.Arbitrary<{ initialEpoch: number; steps: Step[] }> =
  fc.record({
    initialEpoch: fc.nat({ max: 1000 }),
    steps: fc.array(
      fc.record({
        // A meaningful mix of "no change" (advance 0 → delivered) and "changed
        // mid-flight" (advance > 0 → superseded) interleavings.
        advance: fc.nat({ max: 5 }),
        cause: fc.constantFrom<Step["cause"]>("session", "context"),
      }),
      { minLength: 1, maxLength: 6 },
    ),
  });

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("# Feature: web-application, Property 7: Superseded session/context responses are never rendered", () => {
  it("discards any response whose request epoch differs from the live epoch and delivers matching-epoch responses", async () => {
    await fc.assert(
      fc.asyncProperty(scenarioArb, async (scenario) => {
        const state: MutableState = {
          token: "tok-0",
          tenantId: "tenant-0",
          epoch: scenario.initialEpoch,
        };

        // Set per-request before each send; consumed inside the fetch stub
        // while the request is "in flight".
        let pendingAdvance = 0;
        let pendingCause: Step["cause"] = "context";

        vi.stubGlobal(
          "fetch",
          vi.fn(async () => {
            // The request is now in flight. A session change or context switch
            // may land before the response is delivered, advancing the epoch.
            if (pendingAdvance > 0) {
              state.epoch += pendingAdvance;
              if (pendingCause === "session") {
                state.token = `tok-${state.epoch}`;
              } else {
                state.tenantId = `live-${state.epoch}`;
              }
            }
            return new Response(
              JSON.stringify({ data: { getAccountBalances: [] } }),
              { status: 200, headers: { "Content-Type": "application/json" } },
            );
          }),
        );

        const deps: GraphQLClientDeps = {
          getToken: () => state.token,
          getTenantId: () => state.tenantId,
          getEpoch: () => state.epoch,
          onAuthError: () => {},
          url: "/graphql",
        };
        const client = createGraphQLClient(deps);

        for (let i = 0; i < scenario.steps.length; i += 1) {
          const step = scenario.steps[i]!;

          // Make this request's variables unique so the document cache cannot
          // short-circuit it; this is the tenant value stamped into the request.
          state.tenantId = `tenant-${i}`;
          const stampedEpoch = state.epoch;

          pendingAdvance = step.advance;
          pendingCause = step.cause;

          const result = await getAccountBalances(client);

          const liveAtReceipt = state.epoch;
          const superseded = stampedEpoch !== liveAtReceipt;

          if (superseded) {
            // Discarded: never surfaced as current data, substituted with a
            // superseded network-tier error.
            expect(result.ok).toBe(false);
            expect("data" in result).toBe(false);
            if (!result.ok) {
              expect(result.kind).toBe("network");
            }
          } else {
            // Matching epoch: delivered to the view.
            expect(result.ok).toBe(true);
          }
        }

        vi.unstubAllGlobals();
      }),
      { numRuns: 200 },
    );
  });
});
