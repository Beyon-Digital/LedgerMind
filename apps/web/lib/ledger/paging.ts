/**
 * Ledger_View paging — the pure offset/should-fetch helpers.
 *
 * The `Ledger_View` (`app/(dashboard)/ledger/page.tsx`) browses the raw
 * transaction ledger with cursor/offset **infinite scroll** over
 * `getTransactionLedger`. The two decisions that make pagination correct,
 * duplicate-free, and bounded are factored out here as **pure functions** of an
 * immutable {@link LedgerPagingState} so they can be exercised exhaustively by a
 * property test (task 6.2) independent of the DOM:
 *
 * - {@link nextOffset} — the offset of the next page is exactly the count of
 *   already-loaded entries, so the first load uses `offset = 0` (Req 3.1) and
 *   each subsequent load uses `offset = |entries|` (Req 3.2).
 * - {@link shouldFetch} — a fetch is permitted iff none is in flight (no
 *   duplicate in-flight page, Req 3.3), the previous page did not error (the
 *   retry is an explicit user action, Req 3.7), and more entries remain
 *   (fetching ceases once `|entries| === totalCount`, Req 3.4).
 *
 * No monetary value participates in paging; entries carry their `debits`/
 * `credits` as `MonetaryString`s untouched (Req 3.5).
 */

import type { LedgerEntry } from "../graphql/types";

/**
 * The fixed positive page size requested on every `getTransactionLedger` call
 * (Req 3.1). A constant keeps the offset arithmetic deterministic: page `n`
 * spans `[n * LEDGER_PAGE_LIMIT, (n + 1) * LEDGER_PAGE_LIMIT)`.
 */
export const LEDGER_PAGE_LIMIT = 50;

/**
 * The accumulated paging state of the `Ledger_View`.
 *
 * - `entries` — every `LedgerEntry` loaded so far, in load order. Appended to,
 *   never reordered (Req 3.2).
 * - `totalCount` — the server's reported total, or `null` until the first page
 *   resolves. While `null`, more entries are assumed to remain.
 * - `inFlight` — true while a page request is outstanding; gates duplicates
 *   (Req 3.3).
 * - `error` — true when the most recent page request failed; loaded rows are
 *   retained and an explicit retry clears it (Req 3.7).
 */
export interface LedgerPagingState {
  entries: LedgerEntry[];
  totalCount: number | null;
  inFlight: boolean;
  error: boolean;
}

/**
 * The offset of the next page to request: the count of already-loaded entries.
 *
 * This is the single source of offset truth for the `Ledger_View`. With an
 * empty `entries` array it yields `0` (the first load, Req 3.1); after `k`
 * entries are loaded it yields `k` (the next page, Req 3.2).
 */
export function nextOffset(state: LedgerPagingState): number {
  return state.entries.length;
}

/**
 * Whether the `Ledger_View` may issue the next page request.
 *
 * Returns `true` iff all three guards pass:
 * 1. No request is currently in flight — prevents a duplicate in-flight page
 *    (Req 3.3).
 * 2. The previous page did not error — the retry affordance is an explicit user
 *    action, not an automatic refetch (Req 3.7).
 * 3. More entries remain — once the loaded count reaches a known `totalCount`,
 *    fetching ceases (Req 3.4). A `null` `totalCount` (before the first page
 *    resolves) is treated as "more may remain", so the first load proceeds.
 */
export function shouldFetch(state: LedgerPagingState): boolean {
  if (state.inFlight || state.error) {
    return false;
  }
  if (state.totalCount !== null && state.entries.length >= state.totalCount) {
    return false;
  }
  return true;
}
