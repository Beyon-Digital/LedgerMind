"use client";

/**
 * Ledger_View — the raw transaction ledger with cursor/offset infinite scroll.
 *
 * The view loads the first page on mount (`offset = 0`, a fixed positive
 * `limit`) and renders the returned `entries` in the reused `@finops/ui`
 * {@link DataTable} with sticky headers (Req 3.1, 3.6). As the user scrolls to
 * the end of the loaded rows and more entries remain, an `IntersectionObserver`
 * sentinel triggers the next page using `offset = |entries|`, appending the
 * result (Req 3.2). The load-bearing paging decisions live in the pure
 * {@link nextOffset}/{@link shouldFetch} helpers (`lib/ledger/paging.ts`); this
 * component is the thin DOM/effect shell around them.
 *
 * Invariants enforced here:
 * - At most one page is in flight; a synchronous `inFlightRef` guard prevents a
 *   duplicate request for a page already being fetched (Req 3.3).
 * - Fetching ceases once `|entries| === totalCount` (Req 3.4).
 * - `debits`/`credits` render as right-aligned `tabular-nums` `MonetaryString`s
 *   via the shared money cell (Req 3.5).
 * - A page error retains the already-loaded rows and surfaces an end-of-list
 *   retry affordance rather than discarding the view (Req 3.7).
 *
 * The bearer token and `tenantId` are attached by the urql client exchanges
 * (`lib/graphql/client.ts`); this view only issues the typed operation.
 */

import { useCallback, useEffect, useRef, useState } from "react";
import { useClient } from "urql";

import { DataTable } from "@finops/ui";

import { getTransactionLedger } from "@/lib/graphql/operations";
import {
  LEDGER_PAGE_LIMIT,
  nextOffset,
  shouldFetch,
  type LedgerPagingState,
} from "@/lib/ledger/paging";

import { ledgerColumns } from "./columns/ledger-columns";

const INITIAL_STATE: LedgerPagingState = {
  entries: [],
  totalCount: null,
  inFlight: false,
  error: false,
};

export default function LedgerPage(): React.JSX.Element {
  const client = useClient();
  const [state, setState] = useState<LedgerPagingState>(INITIAL_STATE);

  // The latest state, read synchronously inside the fetch callback so the paging
  // helpers always see the live accumulated entries / totalCount rather than a
  // value captured at callback-creation time.
  const stateRef = useRef(state);
  stateRef.current = state;

  // A synchronous in-flight guard: setState is async, so two scroll-end events
  // firing before a re-render would both pass `shouldFetch`. This ref closes
  // that window so at most one page is ever in flight (Req 3.3).
  const inFlightRef = useRef(false);

  const loadNextPage = useCallback(async () => {
    const current = stateRef.current;
    if (inFlightRef.current || !shouldFetch(current)) {
      return;
    }

    inFlightRef.current = true;
    const offset = nextOffset(current);
    setState((prev) => ({ ...prev, inFlight: true, error: false }));

    const result = await getTransactionLedger(client, {
      limit: LEDGER_PAGE_LIMIT,
      offset,
    });

    inFlightRef.current = false;

    setState((prev) => {
      if (!result.ok) {
        // Retain loaded rows; surface an end-of-list retry (Req 3.7).
        return { ...prev, inFlight: false, error: true };
      }
      return {
        ...prev,
        entries: [...prev.entries, ...result.data.entries],
        totalCount: result.data.totalCount,
        inFlight: false,
        error: false,
      };
    });
  }, [client]);

  // First load: request page 0 on mount (Req 3.1).
  useEffect(() => {
    void loadNextPage();
  }, [loadNextPage]);

  // Scroll-end detection: observe a sentinel at the end of the loaded rows and
  // request the next page when it enters the viewport (Req 3.2). Guarded for
  // environments (jsdom/SSR) without IntersectionObserver.
  const sentinelRef = useRef<HTMLDivElement | null>(null);
  useEffect(() => {
    const sentinel = sentinelRef.current;
    if (sentinel === null || typeof IntersectionObserver === "undefined") {
      return;
    }
    const observer = new IntersectionObserver((entries) => {
      if (entries.some((entry) => entry.isIntersecting)) {
        void loadNextPage();
      }
    });
    observer.observe(sentinel);
    return () => observer.disconnect();
  }, [loadNextPage]);

  const allLoaded =
    state.totalCount !== null && state.entries.length >= state.totalCount;

  return (
    <section className="space-y-4">
      <header>
        <h1 className="text-xl font-semibold text-ink">Ledger</h1>
        <p className="text-sm text-muted">
          High-density transaction ledger streamed page-by-page from the API.
        </p>
      </header>

      <DataTable
        columns={ledgerColumns}
        data={state.entries}
        enableRowSelection
        stickyHeader
      />

      {/* End-of-list region: loading indicator, retry affordance, and the
          intersection sentinel that drives the next fetch. */}
      <div className="flex justify-center py-4 text-sm text-muted">
        {state.error ? (
          <button
            type="button"
            onClick={() => {
              // Clear the error so shouldFetch permits the retry, then fetch.
              setState((prev) => ({ ...prev, error: false }));
              // Defer so the cleared state is observed by the next call.
              queueMicrotask(() => void loadNextPage());
            }}
            className="rounded-md border border-border px-3 py-1.5 font-medium text-ink hover:bg-bg"
          >
            Failed to load more — Retry
          </button>
        ) : state.inFlight ? (
          <span role="status" aria-live="polite">
            Loading more…
          </span>
        ) : allLoaded ? (
          <span>All {state.entries.length} entries loaded</span>
        ) : null}
        <div ref={sentinelRef} aria-hidden="true" data-testid="ledger-sentinel" />
      </div>
    </section>
  );
}
