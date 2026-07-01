import fc from "fast-check";
import { describe, expect, it } from "vitest";

import type { LedgerEntry } from "../graphql/types";
import type { MonetaryString } from "../money/decimal";
import {
  LEDGER_PAGE_LIMIT,
  nextOffset,
  shouldFetch,
  type LedgerPagingState,
} from "./paging";

/**
 * # Feature: web-application, Property 5: Ledger pagination is offset-correct,
 * duplicate-free, and bounded
 *
 * Validates: Requirements 3.1, 3.2, 3.3, 3.4
 *
 * For any sequence of scroll-end events and page responses driven through the
 * pure {@link nextOffset}/{@link shouldFetch} helpers:
 *   - each issued fetch uses `offset = |loaded entries|` (Req 3.1 first load
 *     `offset = 0`; Req 3.2 subsequent `offset = |entries|`),
 *   - no fetch is issued while one is in flight (Req 3.3, no duplicate
 *     in-flight page),
 *   - no fetch is issued once `|loaded entries| = totalCount` (Req 3.4).
 *
 * This is a "fast" property: it models the paging state machine over the pure
 * helpers with no DOM. Entries only participate via their count, so their
 * `debits`/`credits` are inert placeholder `MonetaryString`s.
 */

/** Build `count` placeholder ledger entries numbered from `startIndex`. */
function makeEntries(count: number, startIndex: number): LedgerEntry[] {
  return Array.from({ length: count }, (_, i) => {
    const n = startIndex + i;
    return {
      id: `entry-${n}`,
      postedAt: "2024-01-01T00:00:00.000Z",
      description: `entry ${n}`,
      debits: "0.0000" as MonetaryString,
      credits: "0.0000" as MonetaryString,
    };
  });
}

/** The event script the driver replays against the paging state machine. */
type PagingEvent = { kind: "scroll-end" } | { kind: "response" };

const eventArb: fc.Arbitrary<PagingEvent> = fc.oneof(
  fc.constant<PagingEvent>({ kind: "scroll-end" }),
  fc.constant<PagingEvent>({ kind: "response" }),
);

describe("# Feature: web-application, Property 5: Ledger pagination is offset-correct, duplicate-free, and bounded", () => {
  it("issues offset-correct, non-duplicated, bounded fetches for any event sequence", () => {
    fc.assert(
      fc.property(
        // The server-reported grand total, and a random interleaving of
        // scroll-end and response events to replay.
        fc.integer({ min: 0, max: 500 }),
        fc.array(eventArb, { minLength: 0, maxLength: 60 }),
        (totalCount, events) => {
          let state: LedgerPagingState = {
            entries: [],
            totalCount: null,
            inFlight: false,
            error: false,
          };

          // Offsets we have already committed to fetching, to prove no offset
          // is ever fetched twice (duplicate-free).
          const fetchedOffsets: number[] = [];

          for (const event of events) {
            if (event.kind === "scroll-end") {
              if (!shouldFetch(state)) {
                // The guard refused: it must be for a legitimate reason.
                const capped =
                  state.totalCount !== null &&
                  state.entries.length >= state.totalCount;
                expect(state.inFlight || state.error || capped).toBe(true);
                continue;
              }

              const offset = nextOffset(state);

              // (Req 3.1/3.2) The fetch offset equals the loaded-entry count.
              expect(offset).toBe(state.entries.length);

              // (Req 3.3) A fetch is never issued while one is in flight.
              expect(state.inFlight).toBe(false);

              // (Req 3.4) A fetch is never issued once loaded === totalCount.
              if (state.totalCount !== null) {
                expect(state.entries.length).toBeLessThan(state.totalCount);
              }

              // Duplicate-free: offsets are strictly increasing, so no offset
              // is fetched more than once.
              if (fetchedOffsets.length > 0) {
                expect(offset).toBeGreaterThan(
                  fetchedOffsets[fetchedOffsets.length - 1]!,
                );
              }
              fetchedOffsets.push(offset);

              state = { ...state, inFlight: true };
            } else {
              // A response only resolves an in-flight request.
              if (!state.inFlight) {
                continue;
              }

              const remaining = totalCount - state.entries.length;
              const pageSize = Math.max(0, Math.min(LEDGER_PAGE_LIMIT, remaining));
              const page = makeEntries(pageSize, state.entries.length);

              state = {
                entries: [...state.entries, ...page],
                totalCount,
                inFlight: false,
                error: false,
              };

              // Boundedness: the accumulated count never exceeds totalCount.
              expect(state.entries.length).toBeLessThanOrEqual(totalCount);
            }
          }

          // Terminal invariant: once everything that can be loaded is loaded and
          // nothing is in flight, the helper refuses further fetches (Req 3.4).
          if (
            !state.inFlight &&
            state.totalCount !== null &&
            state.entries.length === state.totalCount
          ) {
            expect(shouldFetch(state)).toBe(false);
          }
        },
      ),
      { numRuns: 300 },
    );
  });

  it("drives to completion: repeated scroll/response pairs load exactly totalCount entries then stop", () => {
    fc.assert(
      fc.property(fc.integer({ min: 0, max: 500 }), (totalCount) => {
        let state: LedgerPagingState = {
          entries: [],
          totalCount: null,
          inFlight: false,
          error: false,
        };

        // Alternate scroll-end + response until the helper stops fetching.
        let guard = 0;
        while (shouldFetch(state) && guard < 1000) {
          guard += 1;

          const offset = nextOffset(state);
          expect(offset).toBe(state.entries.length);
          expect(state.inFlight).toBe(false);

          // Issue the fetch, then deliver its response.
          const remaining = totalCount - state.entries.length;
          const pageSize = Math.max(0, Math.min(LEDGER_PAGE_LIMIT, remaining));
          const page = makeEntries(pageSize, state.entries.length);
          state = {
            entries: [...state.entries, ...page],
            totalCount,
            inFlight: false,
            error: false,
          };
        }

        // Fetching ceased exactly at the grand total, with no over-fetch.
        expect(state.entries.length).toBe(totalCount);
        expect(shouldFetch(state)).toBe(false);
      }),
      { numRuns: 300 },
    );
  });
});
