//! Bank activity + reconciliation lane (UX v2.0.1 Phase 4).
//!
//! Wire surface: `/api/v2/finance/commands/recon.*` (flat payloads) +
//! `/api/v2/finance/reads/reconciliation/*`. `reconciliation/session_matches`
//! is missing from the generated client, so all recon reads go through
//! `requestJson` + `unwrapV2Read` here.
//!
//! Session identity is carried in the route (`?session=<id>`) because there
//! is no list-sessions read — the URL is the resumable handle, and a
//! `session_already_open:<uuid>` conflict extracts the existing session id.

import {
  ApiError,
  requestJson,
  unwrapV2Read,
  type CallOptions,
  type JsonRecord,
  type JsonValue,
} from "@finops/api-client";

import type { PagedItems } from "../payments/paymentsLib";

// ---------------------------------------------------------------------------
// Wire row types
// ---------------------------------------------------------------------------

export interface ReconSession {
  session_id: string;
  entity_id: string;
  bank_account_id: string;
  book_id: string;
  window_start: string;
  window_end: string;
  opening_balance: string;
  closing_balance: string;
  currency: string;
  statement_reference: string | null;
  status: string; // OPEN | CLOSED | STALE
  lines_total: number;
  lines_resolved: number;
  checkpoint_seq: number;
  conclusion: JsonRecord | null;
  row_version: number;
}

export interface SessionLine {
  bank_line_id: string;
  session_id: string;
  entity_id: string;
  amount: string;
  direction: string;
  currency: string;
  booking_date: string;
  /** PENDING | COMMITTED | IGNORED | PARKED | ADJUSTED */
  resolution: string;
  match_id: string | null;
  adjustment_id: string | null;
  work_item_id: string | null;
  row_version: number;
}

export interface BankLine {
  bank_line_id: string;
  import_id: string;
  bank_account_id: string;
  source_row_key: string;
  provider_ref: string | null;
  booking_date: string;
  value_date: string | null;
  amount: string;
  currency: string;
  direction: string;
  description: string | null;
  reference: string | null;
  payee: string | null;
  ambiguous: boolean;
  recon_status: string;
}

export interface MatchAllocation {
  side: "left" | "right";
  kind: string; // bank.statement_line | open_item | book.journal_line | other.*
  id: string;
  amount: string;
  currency: string;
  observed_residual: string;
  observed_version: string;
}

export interface ReconMatch {
  match_id: string;
  entity_id: string;
  session_id: string;
  candidate_id: string;
  rule: string;
  policy_id: string;
  policy_version: string;
  policy: JsonValue;
  allocations: { allocations?: MatchAllocation[] } | MatchAllocation[] | JsonValue;
  difference: string;
  /** PROPOSED | CONFIRMED | COMMITTED | REJECTED | REVERSED | SUPERSEDED */
  state: string;
  produced: JsonValue;
  linked_payment_id: string | null;
  committed_command_id: string | null;
  rejected_reason: string | null;
  reversed_at: string | null;
  row_version: number;
}

// ---------------------------------------------------------------------------
// Reads
// ---------------------------------------------------------------------------

function readPath<T>(path: string, params: JsonRecord, options: CallOptions = {}): Promise<T> {
  const qs = new URLSearchParams();
  for (const [k, v] of Object.entries(params)) {
    if (v === undefined || v === null) continue;
    qs.set(k, typeof v === "string" ? v : JSON.stringify(v));
  }
  const suffix = qs.size ? `?${qs.toString()}` : "";
  return requestJson<T>(`${path}${suffix}`, {}, options).then(unwrapV2Read<T>);
}

async function readFound<T>(
  path: string,
  params: JsonRecord,
  options: CallOptions = {},
): Promise<T | null> {
  try {
    return await readPath<T>(path, params, options);
  } catch (e) {
    if (e instanceof ApiError && (e.code === "RESOURCE_NOT_FOUND" || e.status === 404)) return null;
    throw e;
  }
}

const R = "/api/v2/finance/reads/reconciliation";

export function fetchSession(sessionId: string, options: CallOptions = {}) {
  return readFound<ReconSession>(`${R}/fetch_session`, { session_id: sessionId }, options);
}

export function fetchSessionLines(
  sessionId: string,
  options: CallOptions = {},
): Promise<PagedItems<SessionLine>> {
  return readPath<PagedItems<SessionLine>>(
    `${R}/fetch_session_lines`,
    { session_id: sessionId },
    options,
  );
}

export function fetchBankLine(
  bankLineId: string,
  options: CallOptions = {},
): Promise<BankLine | null> {
  return readFound<BankLine>(
    `${R}/fetch_bank_line`,
    {
      bank_line_id: bankLineId,
      for_update: false,
    },
    options,
  );
}

export function fetchMatch(matchId: string, options: CallOptions = {}): Promise<ReconMatch | null> {
  return readFound<ReconMatch>(`${R}/fetch_match`, { match_id: matchId }, options);
}

/** `reconciliation/match_left_lines` answers bank-line ID STRINGS (not rows —
 * verified against the wire: `items:[uuid]`). Resolve each id through
 * `fetch_bank_line` for the evidence rows; a line that 404s is skipped —
 * the allocation list still renders its identity. */
export async function matchLeftLineIds(
  matchId: string,
  options: CallOptions = {},
): Promise<string[]> {
  const res = await readPath<PagedItems<unknown>>(
    `${R}/match_left_lines`,
    { match_id: matchId },
    options,
  );
  return (res.items ?? [])
    .map((i) =>
      typeof i === "string"
        ? i
        : i && typeof i === "object"
          ? ((i as { bank_line_id?: string; id?: string }).bank_line_id ??
            (i as { bank_line_id?: string; id?: string }).id ??
            null)
          : null,
    )
    .filter((i): i is string => !!i);
}

export async function matchLeftLines(
  matchId: string,
  options: CallOptions = {},
): Promise<BankLine[]> {
  const ids = await matchLeftLineIds(matchId, options);
  const lines = await Promise.all(ids.map((id) => fetchBankLine(id, options)));
  return lines.filter((l): l is BankLine => l != null);
}

/** Session matches — defaults to the open lifecycle states. */
export function sessionMatches(
  sessionId: string,
  state: string | null = null,
  options: CallOptions = {},
): Promise<PagedItems<ReconMatch>> {
  return readPath<PagedItems<ReconMatch>>(
    `${R}/session_matches`,
    {
      session_id: sessionId,
      state: state ?? null,
      limit: 50,
    },
    options,
  );
}

// ---------------------------------------------------------------------------
// Command payloads (flat, matching the specs.rs decoders)
// ---------------------------------------------------------------------------

export function sessionOpenPayload(input: {
  bank_account_id: string;
  window_start: string;
  window_end: string;
  opening_balance: string;
  closing_balance: string;
  statement_reference?: string | null;
}): JsonRecord {
  return {
    bank_account_id: input.bank_account_id,
    window_start: input.window_start,
    window_end: input.window_end,
    opening_balance: input.opening_balance,
    closing_balance: input.closing_balance,
    statement_reference: input.statement_reference ?? null,
  };
}

/** The default bank.recon tolerance policy — conservative bounds inside the
 * engine's ceilings. Amount tolerance is a Monetary_String. */
export function defaultTolerancePolicy(): JsonRecord {
  return {
    policy_id: "bank.recon",
    policy_version: "v1",
    amount_tolerance: "0.0000",
    date_window_days: 7,
    window_size: 64,
    max_group_size: 8,
    max_candidates_per_anchor: 8,
    max_subset_evaluations: 100_000,
    enabled_rules: ["one_to_one", "partial_one_to_one", "one_to_many", "many_to_one"],
  };
}

export function candidatesPayload(sessionId: string): JsonRecord {
  return { session_id: sessionId, policy: defaultTolerancePolicy() };
}

export function matchConfirmPayload(matchId: string, expectedVersion?: number | null): JsonRecord {
  return { match_id: matchId, expected_version: expectedVersion ?? null };
}

export function matchCommitPayload(
  matchId: string,
  expectedVersion?: number | null,
  accountingDate?: string | null,
): JsonRecord {
  return {
    match_id: matchId,
    expected_version: expectedVersion ?? null,
    accounting_date: accountingDate ?? null,
  };
}

export function matchRejectPayload(matchId: string, reason: string | null): JsonRecord {
  return { match_id: matchId, reason };
}

export function lineParkPayload(
  sessionId: string,
  bankLineId: string,
  reason: string | null,
): JsonRecord {
  return { session_id: sessionId, bank_line_id: bankLineId, reason };
}

export function lineIgnorePayload(
  sessionId: string,
  bankLineId: string,
  reason: string,
): JsonRecord {
  return { session_id: sessionId, bank_line_id: bankLineId, reason };
}

export function sessionClosePayload(
  sessionId: string,
  expectedVersion?: number | null,
): JsonRecord {
  return { session_id: sessionId, expected_version: expectedVersion ?? null };
}

// ---------------------------------------------------------------------------
// Pure helpers (unit-tested)
// ---------------------------------------------------------------------------

/** Normalize match allocations into the flat member list — the wire shape
 * is `{allocations:[{side,kind,id,amount,...}]}` per matches.rs. */
export function matchAllocations(m: Pick<ReconMatch, "allocations">): MatchAllocation[] {
  const raw = m.allocations as { allocations?: unknown } | unknown;
  const list =
    raw && typeof raw === "object" && !Array.isArray(raw)
      ? (raw as { allocations?: unknown }).allocations
      : raw;
  if (!Array.isArray(list)) return [];
  return list
    .map((a) => {
      if (!a || typeof a !== "object") return null;
      const o = a as Record<string, unknown>;
      if (typeof o.id !== "string" || typeof o.side !== "string") return null;
      return {
        side: o.side === "right" ? "right" : "left",
        kind: typeof o.kind === "string" ? o.kind : "other",
        id: o.id,
        amount: typeof o.amount === "string" ? o.amount : "0.0000",
        currency: typeof o.currency === "string" ? o.currency : "",
        observed_residual: typeof o.observed_residual === "string" ? o.observed_residual : "0.0000",
        observed_version: typeof o.observed_version === "string" ? o.observed_version : "0",
      } as MatchAllocation;
    })
    .filter((a): a is MatchAllocation => a !== null);
}

/** Right-side allocations describe the ledger subjects the bank line lands
 * against (open items, journal lines). */
export function rightAllocations(m: Pick<ReconMatch, "allocations">): MatchAllocation[] {
  return matchAllocations(m).filter((a) => a.side === "right");
}

/** Match state → whether it still needs a human decision. */
export function matchNeedsDecision(state: string | null | undefined): boolean {
  return state === "PROPOSED" || state === "CONFIRMED";
}

/** Produced payload → did the match mint a new payment (vs linking an
 * already-recorded one)? `bank-matched` distinguishes the two honestly. */
export function matchProducedPayment(produced: unknown): string[] {
  if (!produced || typeof produced !== "object") return [];
  const o = produced as Record<string, unknown>;
  const payments = o.payments;
  if (Array.isArray(payments)) {
    return payments
      .map((p) => (typeof p === "string" ? p : (p as Record<string, unknown>)?.payment_id))
      .filter((x): x is string => typeof x === "string");
  }
  return [];
}

/** Session close gate — all lines resolved and opening+Σsigned==closing —
 * the server enforces it; this only predicts it for the button state. */
export function sessionCloseReady(
  s: Pick<ReconSession, "status" | "lines_total" | "lines_resolved">,
): boolean {
  return s.status === "OPEN" && s.lines_total > 0 && s.lines_resolved >= s.lines_total;
}

/** The picture for a bank line: which way the money went. */
export function directionIcon(direction: string): "money-in" | "money-out" | "bank" {
  if (direction === "CREDIT") return "money-in";
  if (direction === "DEBIT") return "money-out";
  return "bank";
}
