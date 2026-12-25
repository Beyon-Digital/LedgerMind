//! HC07 — the active SPA's v2 finance surface.
//!
//! `accounting-api.ts` stays the v1 perimeter (media, copilot delegates, tax,
//! reports, overview — see the gap list in the HC07 evidence). Everything
//! book-scoped finance that the v2 surface already serves lives here so pages
//! share ONE scope resolution, ONE paging loop, ONE idempotency strategy.

import { useQuery, type UseQueryResult } from "@tanstack/react-query";
import {
  commandIdempotencyKey,
  financeV2,
  financeV2Api,
  formatScaled,
  isMoneyString,
  scaledMoney,
  unwrapV2Read,
  type CallOptions,
  type ExecutionResult,
  type JsonRecord,
} from "@finops/api-client";

import { stale, workspaceKeys } from "./query";

// ---------------------------------------------------------------------------
// Scope: tenant → entity → active primary book
// ---------------------------------------------------------------------------

/** The active primary book for the signed-in entity (per the v2 context
 * read). `null` while the entity is unprovisioned — pages must render the
 * honest empty state, never fabricate an id. */
export async function activePrimaryBookId(options: CallOptions = {}): Promise<string | null> {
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

/** Completeness guard ported from the retired accounts-page fixture (HC11-B):
 * a row missing any rendered field is dropped rather than surfaced as a
 * placeholder row — the wire is typed, but a partial projection must never
 * render a half-empty account. */
function isCompleteBookAccount(row: BookAccount): boolean {
  return Boolean(row.account_number && row.account_name && row.balance);
}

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
    accounts.push(...(res.items ?? []).filter(isCompleteBookAccount));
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
    if (!res.next_cursor || (items.length > 0 && items[0]!.account_number > number)) return null;
    cursor = res.next_cursor;
  }
  return null;
}

/** `reads/core/account?id=` — the balance-projected single row. */
export async function getBookAccount(
  bookId: string,
  accountId: string,
  options: CallOptions = {},
): Promise<BookAccount | null> {
  return (await financeV2Api.reads.account(
    accountId,
    { book_id: bookId },
    options,
  )) as BookAccount | null;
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
 * page cannot render the cumulative column the v1 ledger read provided. */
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
      next_cursor: typeof res.page?.next_cursor === "string" ? res.page.next_cursor : null,
      has_more: res.page?.has_more === true,
    },
  };
}

// ---------------------------------------------------------------------------
// Money display + journal-entry draft gates (ported HC11-B fixtures)
// ---------------------------------------------------------------------------

/** Non-blocking marker shown when a wire value is not a Monetary_String —
 * the retired MoneyCell contract: flag the cell, never substitute a numeric
 * approximation. */
export const INVALID_MONEY_MARKER = "—";

/** Display guard for money arriving off the wire: a valid Monetary_String
 * renders verbatim (the server already returns canonical scale-4 form);
 * anything else renders {@link INVALID_MONEY_MARKER}. */
export function displayMoney(value: string | undefined | null): string {
  const trimmed = (value ?? "").trim();
  return isMoneyString(trimmed) ? trimmed : INVALID_MONEY_MARKER;
}

export interface JournalDraftLine {
  debit: string;
  credit: string;
}

export interface JournalTotals {
  debitTotal: string;
  creditTotal: string;
  difference: string;
  /** Exact-decimal debit total equals credit total. */
  balanced: boolean;
  /** Every non-empty amount parses as a Monetary_String. */
  valid: boolean;
}

/** Exact-decimal totals for journal line drafts — the retired
 * JournalEntryForm `computeTotals` contract (HC11-B): empty fields read as
 * zero, an unparseable amount marks the draft invalid (totals still computed
 * over the parseable amounts), and the entry is `balanced` iff the
 * exact-decimal debit total equals the credit total — the submit gate. */
export function journalTotals(lines: readonly JournalDraftLine[]): JournalTotals {
  let valid = true;
  let debits = 0n;
  let credits = 0n;
  for (const line of lines) {
    const debit = (line.debit ?? "").trim();
    const credit = (line.credit ?? "").trim();
    if (debit !== "" && !isMoneyString(debit)) valid = false;
    if (credit !== "" && !isMoneyString(credit)) valid = false;
    debits += scaledMoney(debit || "0");
    credits += scaledMoney(credit || "0");
  }
  return {
    debitTotal: formatScaled(debits),
    creditTotal: formatScaled(credits),
    difference: formatScaled(debits - credits),
    balanced: debits === credits,
    valid,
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

/** Post a manual journal through `journal.post` with the content-derived
 * idempotency key and `commandWithRecovery`: a transport failure retries the
 * SAME key once, then resolves the recorded outcome instead of risking a
 * double post. Returns the execution result (receipt + effects). */
export async function postJournalEntry(
  tenantId: string,
  bookId: string,
  input: { description: string; accounting_date: string; lines: JournalPostLineInput[] },
  options: CallOptions = {},
  /** How often the server has refused this entry. Its receipt is kept under the
   * key it refused, so the next try needs one of its own to be judged again. */
  refusals = 0,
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
  const key = commandIdempotencyKey(
    `journal.post:${tenantId}`,
    refusals > 0 ? { payload, refusals } : payload,
  );
  // The command claim binds the book through the `x-book-id` header
  // (RequestSelection) — the payload field alone is not the scope.
  return financeV2Api.commandWithRecovery("journal.post", payload, key, {
    ...options,
    headers: { "x-book-id": bookId, ...options.headers },
  });
}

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
  /** `TOOL_READ`, `TOOL_PREVIEW`, `AGENT_RUN` or `NONE`. */
  action_kind: string;
  /** The typed action payload; an agent run holds `{trigger, daily_cap}`. */
  action: Record<string, unknown>;
  max_runs: number;
  /** Compare-and-set token every state change must send back. */
  row_version: number;
  /** The person an agent run acts as (whoever turned it on); null otherwise. */
  run_as_user_id: string | null;
  /** The UTC day `runs_today` counts, and runs queued on it. */
  runs_day: string | null;
  runs_today: number;
}

export async function listAutomations(options: CallOptions = {}): Promise<AutomationRead[]> {
  const res = unwrapV2Read<{ items?: AutomationRead[] }>(
    await financeV2.reads.readCopilotListAutomations({}, options),
  );
  return res.items ?? [];
}
