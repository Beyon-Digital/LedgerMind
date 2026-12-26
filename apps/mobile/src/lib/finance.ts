//! HC07 — the Expo app's v2 finance surface (mirrors apps/web/src/lib/finance.ts).
//!
//! `accountingApi` stays the v1 perimeter (media, copilot delegates, tax,
//! reports, overview — see the gap list in the HC07 evidence). Everything
//! book-scoped finance that the v2 surface already serves lives here so
//! screens share ONE scope resolution, ONE paging loop, ONE idempotency
//! strategy.

import { useQuery, type UseQueryResult } from "@tanstack/react-query";
import {
  financeV2,
  financeV2Api,
  unwrapV2Read,
  type CallOptions,
  type ExecutionResult,
  type JsonRecord,
} from "@finops/api-client";

import { Refused } from "./attempt-key";
import { stale, workspaceKeys } from "./query";

// ---------------------------------------------------------------------------
// Scope: tenant → entity → active primary book
// ---------------------------------------------------------------------------

/** The active primary book for the signed-in entity (per the v2 context
 * read). `null` while the entity is unprovisioned — screens must render the
 * honest empty state, never fabricate an id. */
export async function activePrimaryBookId(
  options: CallOptions = {},
): Promise<string | null> {
  // Generated-client calls return the wire envelope — unwrap `{ok,data}`.
  // The handler serializes `Option<Uuid>` → `data` is a bare uuid string
  // (or null), NOT a book row object.
  const data = unwrapV2Read<unknown>(
    await financeV2.reads.readContextActivePrimaryBook({}, options),
  );
  if (typeof data === "string") return data;
  const id = (data as JsonRecord | null)?.["id"];
  return typeof id === "string" ? id : null;
}

/** React-Query wrapper — tenant-scoped key (`["lm", t, "finance-book"]`), so
 * a workspace switch can never serve tenant-A's book to tenant-B. Returns
 * `data === null` (not undefined) for a provisioned-but-bookless entity so
 * `enabled: book != null` gates cleanly. */
export function usePrimaryBook(): UseQueryResult<string | null> {
  return useQuery({
    queryKey: workspaceKeys.financeBook(),
    queryFn: () => activePrimaryBookId(),
    staleTime: stale.accounts,
  });
}

// ---------------------------------------------------------------------------
// Accounts
// ---------------------------------------------------------------------------

export interface BookAccount {
  id: string;
  account_number: string;
  account_name: string;
  account_type: string;
  is_active: boolean;
  /** Exact money string (NUMERIC(28,4)) — never coerce to number. */
  balance: string;
}

interface AccountsPage {
  items: BookAccount[];
  next_cursor: string | null;
  watermark?: JsonRecord | null;
}

const MAX_ACCOUNT_PAGES = 40; // 200/page → 8k accounts; honest cap, not a loop forever.

/** Full chart of accounts for the book — `reads/core/accounts` is keyset-
 * paged on (account_number, id); the UI lists the whole chart, so we fold
 * pages here (bounded). */
export async function listBookAccounts(
  bookId: string,
  options: CallOptions = {},
): Promise<BookAccount[]> {
  const accounts: BookAccount[] = [];
  let cursor: string | undefined;
  for (let page = 0; page < MAX_ACCOUNT_PAGES; page++) {
    const res = (await financeV2Api.reads.accounts(
      { book_id: bookId, limit: 200, cursor },
      options,
    )) as AccountsPage;
    accounts.push(...(res.items ?? []));
    if (!res.next_cursor) break;
    cursor = res.next_cursor;
  }
  return accounts;
}

/** Resolve one account by number — the list is ordered by account_number, so
 * a page whose first row already sorts past `number` ends the scan. */
export async function findAccountByNumber(
  bookId: string,
  number: string,
  options: CallOptions = {},
): Promise<BookAccount | null> {
  let cursor: string | undefined;
  for (let page = 0; page < MAX_ACCOUNT_PAGES; page++) {
    const res = (await financeV2Api.reads.accounts(
      { book_id: bookId, limit: 200, cursor },
      options,
    )) as AccountsPage;
    const items = res.items ?? [];
    const hit = items.find((a) => a.account_number === number);
    if (hit) return hit;
    if (
      !res.next_cursor ||
      (items.length > 0 && items[0]!.account_number > number)
    )
      return null;
    cursor = res.next_cursor;
  }
  return null;
}

// ---------------------------------------------------------------------------
// Per-account journal lines (temporal read — requires audit:read)
// ---------------------------------------------------------------------------

export interface AccountLine {
  line_id: string;
  journal_id: string;
  ordinal: number;
  account_id: string;
  account_number: string;
  accounting_date: string;
  head_seq: number;
  debit: string;
  credit: string;
  currency: string;
  journal_date: string;
  journal_description: string;
  command_id: string | null;
  reversal_of: string | null;
  posted_at: string;
  drilldown?: JsonRecord;
}

export interface AccountLinesPage {
  rows: AccountLine[];
  page: { next_cursor: string | null; has_more: boolean };
}

/** `temporal/journal_lines` scoped to one account — keyset cursor flow.
 * GAP (reported): the rows carry no per-line running balance, so the detail
 * screen cannot render the cumulative column the v1 ledger read provided. */
export async function listAccountLines(
  bookId: string,
  accountId: string,
  cursor: string | null,
  limit = 25,
  options: CallOptions = {},
): Promise<AccountLinesPage> {
  const res = unwrapV2Read<{
    rows?: AccountLine[];
    page?: { next_cursor?: unknown; has_more?: unknown };
  }>(
    await financeV2.reads.readTemporalJournalLines(
      {
        spec: {
          book_id: bookId,
          account_id: accountId,
          from: null,
          to: null,
          manifest_id: null,
          currency: null,
          cursor,
          limit,
        },
      },
      options,
    ),
  );
  return {
    rows: res.rows ?? [],
    page: {
      next_cursor:
        typeof res.page?.next_cursor === "string" ? res.page.next_cursor : null,
      has_more: res.page?.has_more === true,
    },
  };
}

// ---------------------------------------------------------------------------
// Journal posting — persistent idempotency + receipt-based recovery
// ---------------------------------------------------------------------------

export interface JournalPostLineInput {
  account_number: string;
  debit: string;
  credit: string;
}

/** Post a manual journal. `key` belongs to the entry on screen: two equal
 * journals are two journals. Resolves only once it is recorded. */
export async function postJournalEntry(
  bookId: string,
  input: {
    description: string;
    accounting_date: string;
    lines: JournalPostLineInput[];
  },
  key: string,
  options: CallOptions = {},
): Promise<ExecutionResult> {
  const payload = {
    book_id: bookId,
    accounting_date: input.accounting_date,
    description: input.description,
    lines: input.lines.map((line) => ({
      account_number: line.account_number,
      debit: line.debit,
      credit: line.credit,
    })),
  };
  // The command claim binds the book through the `x-book-id` header
  // (RequestSelection) — the payload field alone is not the scope.
  return recorded(
    await financeV2Api.commandWithRecovery("journal.post", payload, key, {
      ...options,
      headers: { "x-book-id": bookId, ...options.headers },
    }),
  );
}

/** A command can answer with a recorded refusal: that is not a success. */
export function recorded(result: ExecutionResult): ExecutionResult {
  const { receipt } = result;
  if (receipt?.state === "SUCCEEDED") return result;
  throw new Refused(
    receipt?.error_reason ??
      receipt?.error_code ??
      "It did not go through. Nothing was recorded.",
  );
}

/** Adds an account, or changes the one with that number. */
export const upsertAccount = async (
  spec: { account_number: string; account_name: string; account_type: string },
  key: string,
): Promise<ExecutionResult> =>
  recorded(
    await financeV2Api.commandWithRecovery(
      "core.accounts.upsert",
      { ...spec, is_active: true },
      key,
    ),
  );

// ---------------------------------------------------------------------------
// Copilot automations (v2 read — requires audit:read)
// ---------------------------------------------------------------------------

export interface AutomationRead {
  automation_id: string;
  name: string;
  profile_id: string | null;
  schedule_kind: string;
  approval_mode: string;
  state: string;
  runs_count: number;
  next_due_at: string | null;
}

export async function listAutomations(
  options: CallOptions = {},
): Promise<AutomationRead[]> {
  const res = unwrapV2Read<{ items?: AutomationRead[] }>(
    await financeV2.reads.readCopilotListAutomations({}, options),
  );
  return res.items ?? [];
}
