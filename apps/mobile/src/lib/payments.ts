//! Dependent-actions wire surface for the native app (UX v2.0.1 Phase 4):
//! payments (prepare → approve → record, or a bank file) and the bank
//! recon session/match lane.
//!
//! Same contract as `apps/web/src/features/payments/paymentsLib.ts`:
//! commands post `{idempotency_key, payload}` with an entry's or a decision's key and
//! `commandWithRecovery` (transport failure → same-key retry → outcome
//! resolution; NEVER a fresh payment because a response disappeared). Money
//! stays a Monetary_String everywhere.

import {
  ApiError,
  financeV2Api,
  loadPayingAccounts,
  requestJson,
  unwrapV2Read,
  type CallOptions,
  type CommandReceipt,
  type JsonRecord,
  type JsonValue,
  type OwnBankAccount,
  type PaidBy,
} from "@finops/api-client";

import { recoveryRoute } from "./settings";
import { activeTenantId } from "./workspace";
import {
  decide,
  CHANGED_AFTER_RECORDING,
  changedAfterRecording,
} from "./attempt-key";
import { recorded } from "./finance";

// ---------------------------------------------------------------------------
// Wire row types
// ---------------------------------------------------------------------------

export interface PagedItems<T> {
  items: T[];
  next_cursor: string | null;
}

export interface PaymentTarget {
  open_item_id: string;
  amount: string;
}

export interface PaymentIntent {
  intent_id: string;
  entity_id: string;
  book_id: string;
  party_id: string;
  /** None on a payment made by hand. */
  beneficiary_id: string | null;
  funding_account_id: string;
  value_date: string;
  connector: string;
  /** By hand: how it was paid, and the person's own reference. */
  paid_by?: string | null;
  paid_reference?: string | null;
  targets: PaymentTarget[] | JsonValue;
  /** In words by `stateWords`. */
  lifecycle: string;
  total: string;
  currency: string;
  approval_id?: string | null;
  payment_id?: string | null;
  row_version: number;
  [k: string]: unknown;
}

export interface PaymentRecord {
  payment_id: string;
  intent_id?: string | null;
  settlement_id?: string | null;
  journal_id?: string | null;
  provider_ref?: string | null;
  book_id?: string | null;
  channel?: string;
  /** How it was paid, and the person's own reference. */
  method?: string | null;
  reference?: string | null;
  /** REVERSED once it was taken back. */
  lifecycle?: string;
  amount?: string;
  currency?: string;
  accounting_date?: string | null;
  unapplied_amount?: string | null;
  [k: string]: unknown;
}

export interface ApprovalRow {
  approval_id: string;
  entity_id: string;
  book_id?: string | null;
  operation: string;
  bound_digest?: string | null;
  source_kind?: string | null;
  source_id?: string | null;
  amount?: string | null;
  currency?: string | null;
  beneficiary_id?: string | null;
  requester?: string | null;
  expires_at?: string | null;
  state: string;
  decision_reason?: string | null;
  /** What the approver is shown; for a payment, who it goes to. */
  impact_preview?: JsonRecord;
  row_version: number;
  [k: string]: unknown;
}

export interface DispatchRow {
  dispatch_id: string;
  connection_id: string;
  intent_id: string;
  effect_id: string;
  provider: string;
  provider_ref?: string | null;
  amount: string;
  currency: string;
  party_id: string;
  beneficiary_id: string;
  value_date: string;
  /** ACCEPTED | SUBMITTED | SETTLED | FAILED | REFUNDED | CHARGEBACK */
  state: string;
  payment_id?: string | null;
  submission_attempts: number;
  created_at?: string | null;
  [k: string]: unknown;
}

export interface OpenItem {
  open_item_id: string;
  party_id: string;
  book_id: string;
  document_number: string;
  currency: string;
  original_amount: string;
  open_amount: string;
  posted_date: string;
  due_date: string | null;
  beneficiary_id?: string | null;
  beneficiary_revision?: number | null;
  lifecycle: string;
  hold_state: string;
  allocated_total: string;
  [k: string]: unknown;
}

export interface ContactRow {
  id: string;
  kind: string;
  name: string;
  party_id?: string | null;
  is_active?: boolean;
  [k: string]: unknown;
}

export interface CashAccountRow {
  cash_account_id: string;
  cash_key: string;
  revision: number;
  /** The chart-of-accounts id — this is what `payments.prepare` expects as
   * `funding_account_id` (NOT `cash_account_id`, the treasury mapping row). */
  account_id: string;
  bank_account_id: string | null;
  role: string;
  currency: string;
  restricted_amount: string;
  status: string;
}

export interface AllocationEvent {
  allocation_id: string;
  open_item_id: string;
  settlement_id: string;
  seq: number;
  kind: string;
  amount: string;
  currency: string;
  accounting_date: string;
  payment_id?: string | null;
  journal_id?: string | null;
  [k: string]: unknown;
}

// ---------------------------------------------------------------------------
// Reads (raw requestJson — several ops aren't in the generated client)
// ---------------------------------------------------------------------------

function readPath<T>(
  path: string,
  params: JsonRecord,
  options: CallOptions = {},
): Promise<T> {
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
    if (
      e instanceof ApiError &&
      (e.code === "RESOURCE_NOT_FOUND" || e.status === 404)
    )
      return null;
    throw e;
  }
}

export function getPaymentIntent(intentId: string, options: CallOptions = {}) {
  return readFound<PaymentIntent>(
    "/api/v2/finance/reads/settlements/get_intent",
    {
      intent_id: intentId,
    },
    options,
  );
}

export function getPaymentRecord(paymentId: string, options: CallOptions = {}) {
  return readFound<PaymentRecord>(
    "/api/v2/finance/reads/settlements/get_payment",
    {
      payment_id: paymentId,
    },
    options,
  );
}

export function getApproval(approvalId: string, options: CallOptions = {}) {
  return readFound<ApprovalRow>(
    "/api/v2/finance/reads/workflow/get_approval",
    {
      approval_id: approvalId,
    },
    options,
  );
}

export function listApprovals(state: string, options: CallOptions = {}) {
  return readPath<PagedItems<ApprovalRow>>(
    "/api/v2/finance/reads/workflow/list_approvals",
    {
      state,
      limit: 50,
    },
    options,
  );
}

export function listOpenItems(
  filter: {
    party_id?: string | null;
    lifecycle?: "OPEN" | "SETTLED" | "WRITTEN_OFF" | "CLOSED" | null;
    /** Book scope binds through `x-book-id` — reads without it 403
     * `book_required`. */
    bookId?: string | null;
  },
  options: CallOptions = {},
): Promise<PagedItems<OpenItem>> {
  const book = filter.bookId ?? null;
  return readPath<PagedItems<OpenItem>>(
    "/api/v2/finance/reads/payables/list_open_items",
    {
      filter: {
        party_id: filter.party_id ?? null,
        lifecycle: filter.lifecycle ?? "OPEN",
        hold_state: null,
        cursor: null,
        limit: 200,
      },
    },
    book
      ? { ...options, headers: { "x-book-id": book, ...options.headers } }
      : options,
  );
}

export function getOpenItem(
  openItemId: string,
  bookId: string | null,
  options: CallOptions = {},
) {
  return readFound<OpenItem>(
    "/api/v2/finance/reads/payables/get_open_item",
    { open_item_id: openItemId },
    bookId
      ? { ...options, headers: { "x-book-id": bookId, ...options.headers } }
      : options,
  );
}

export function listContacts(
  kind: "VENDOR" | "CUSTOMER",
  options: CallOptions = {},
) {
  return readPath<PagedItems<ContactRow>>(
    "/api/v2/finance/reads/commercial/list_contacts",
    {
      kind,
      limit: 100,
    },
    options,
  );
}

/** `treasury/list_cash_accounts` — book scope binds through `x-book-id`;
 * without it the read 403s `book_required`. The workspace's own bank accounts
 * are listed too: most workspaces declare none. */
export async function listCashAccounts(
  bookId: string | null = null,
  options: CallOptions = {},
) {
  return loadPayingAccounts<CashAccountRow>(
    readPath<{ cash_accounts?: CashAccountRow[] }>(
      "/api/v2/finance/reads/treasury/list_cash_accounts",
      {},
      bookId
        ? { ...options, headers: { "x-book-id": bookId, ...options.headers } }
        : options,
    ),
    readPath<{ items?: OwnBankAccount[] }>(
      "/api/v2/finance/reads/banking/list_accounts",
      {},
      options,
    ),
  );
}

export function listSettlementAllocations(
  settlementId: string,
  options: CallOptions = {},
) {
  return readPath<PagedItems<AllocationEvent>>(
    "/api/v2/finance/reads/payables/list_allocations_for_settlement",
    { settlement_id: settlementId },
    options,
  );
}

// ---------------------------------------------------------------------------
// Commands — commandWithRecovery, never optimistic, a refusal never a success.
// ---------------------------------------------------------------------------

export interface CommandOutcome {
  receipt: CommandReceipt;
  result: JsonRecord;
  recovered?: boolean;
}

export async function runV2Command(
  operation: string,
  payload: JsonRecord,
  opts: {
    bookId?: string | null;
    /** An entry's own key (a payment being prepared). A decision on one record
     * goes without: see `attempt-key`. */
    entry?: string;
    /** Opens the recovery screen a closed period or an unknown outcome has. */
    recovery?: { back: string; open: (route: string) => void };
  } & CallOptions = {},
): Promise<CommandOutcome> {
  const { bookId, recovery, entry, ...call } = opts;
  const send = async (key: string): Promise<CommandOutcome> => {
    try {
      const answer = await financeV2Api.commandWithRecovery(
        operation,
        payload,
        key,
        {
          ...call,
          headers: bookId
            ? { "x-book-id": bookId, ...call.headers }
            : call.headers,
        },
      );
      const { receipt } = recorded(answer);
      return {
        receipt: receipt as unknown as CommandReceipt,
        result: (receipt.result ?? {}) as JsonRecord,
        recovered: answer.recovered,
      };
    } catch (error) {
      const route = recoveryRoute(error, {
        operation,
        idempotencyKey: key,
        back: recovery?.back,
      });
      if (route) recovery?.open(route);
      throw error;
    }
  };
  return entry
    ? send(entry)
    : decide(operation, [activeTenantId(), payload], send);
}

export function commandErrorText(error: unknown): string {
  if (changedAfterRecording(error)) return CHANGED_AFTER_RECORDING;
  if (error instanceof ApiError) return error.message;
  if (error instanceof Error) return error.message;
  return "The command did not go through.";
}

export function extractUuid(text: string | null | undefined): string | null {
  if (!text) return null;
  const m = text.match(
    /[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}/,
  );
  return m ? m[0] : null;
}

export function preparePayload(input: {
  party_id: string;
  book_id: string;
  targets: PaymentTarget[];
  funding_account_id: string;
  value_date: string;
  ttl_secs?: number;
  /** A bank file pays an account; by hand, a person says how. */
  pay:
    | { connector: "LIVE"; beneficiary_id: string }
    | {
        connector: "SANDBOX";
        paid_by: PaidBy;
        paid_reference: string | null;
      };
}): JsonRecord {
  const { pay, ...rest } = input;
  return {
    ...rest,
    ...pay,
    targets: input.targets.map((t) => ({ ...t })),
  } as JsonRecord;
}

export function approvePayload(
  intentId: string,
  decision: "APPROVE" | "REJECT",
  reason?: string | null,
): JsonRecord {
  return { intent_id: intentId, decision, reason: reason ?? null };
}

export function releasePayload(
  intentId: string,
  bookId: string,
  accountingDate?: string,
  /** Only when the payment has none: the server takes it once. */
  reference?: string | null,
): JsonRecord {
  return {
    intent_id: intentId,
    book_id: bookId,
    accounting_date: accountingDate ?? null,
    ...(reference ? { paid_reference: reference } : {}),
  };
}

export function parseTargets(
  raw: PaymentTarget[] | JsonValue | undefined,
): PaymentTarget[] {
  if (!Array.isArray(raw)) return [];
  return raw
    .map((t) => {
      if (!t || typeof t !== "object") return null;
      const o = t as Record<string, unknown>;
      return typeof o.open_item_id === "string" && typeof o.amount === "string"
        ? { open_item_id: o.open_item_id, amount: o.amount }
        : null;
    })
    .filter((t): t is PaymentTarget => t !== null);
}

export function intentStage(lifecycle: string | null | undefined) {
  switch (lifecycle) {
    case "PREPARED":
      return "prepared";
    case "APPROVED":
      return "approved";
    case "RELEASED_SANDBOX":
      return "released";
    case "RELEASED_TO_FILE":
    case "PAID":
    case "FILE_RETURNED":
      return "file";
    case "RELEASE_DISABLED":
      return "parked";
    case "REJECTED":
    case "CANCELLED":
      return "closed";
    default:
      return "unknown";
  }
}

export function isPaymentApproval(
  a: Pick<ApprovalRow, "operation" | "source_kind">,
): boolean {
  return (
    a.operation === "payments.release" || a.source_kind === "payment_intents"
  );
}

export function approvalTargetsIntent(
  a: ApprovalRow,
  intentId: string,
): boolean {
  return a.source_id === intentId || a.bound_digest === intentId;
}

// ---------------------------------------------------------------------------
// Bank recon (session/match/line) — raw reads + flat command payloads.
// ---------------------------------------------------------------------------

export interface ReconSession {
  session_id: string;
  bank_account_id: string;
  book_id: string;
  window_start: string;
  window_end: string;
  opening_balance: string;
  closing_balance: string;
  currency: string;
  status: string;
  lines_total: number;
  lines_resolved: number;
  conclusion: JsonRecord | null;
  row_version: number;
  [k: string]: unknown;
}

export interface SessionLine {
  bank_line_id: string;
  session_id: string;
  amount: string;
  direction: string;
  currency: string;
  booking_date: string;
  resolution: string;
  match_id: string | null;
  row_version: number;
  [k: string]: unknown;
}

export interface MatchAllocation {
  side: "left" | "right";
  kind: string;
  id: string;
  amount: string;
  currency: string;
}

export interface ReconMatch {
  match_id: string;
  session_id: string;
  rule: string;
  policy_id: string;
  policy_version: string;
  allocations: { allocations?: MatchAllocation[] } | JsonValue;
  difference: string;
  state: string;
  produced: JsonValue;
  linked_payment_id: string | null;
  row_version: number;
  [k: string]: unknown;
}

const R = "/api/v2/finance/reads/reconciliation";

export function fetchSession(sessionId: string, options: CallOptions = {}) {
  return readFound<ReconSession>(
    `${R}/fetch_session`,
    { session_id: sessionId },
    options,
  );
}

export function fetchSessionLines(
  sessionId: string,
  options: CallOptions = {},
) {
  return readPath<PagedItems<SessionLine>>(
    `${R}/fetch_session_lines`,
    { session_id: sessionId },
    options,
  );
}

export function fetchBankLine(bankLineId: string, options: CallOptions = {}) {
  return readFound<{
    bank_line_id: string;
    booking_date: string;
    amount: string;
    currency: string;
    direction: string;
    description: string | null;
    payee: string | null;
    reference: string | null;
  }>(
    `${R}/fetch_bank_line`,
    { bank_line_id: bankLineId, for_update: false },
    options,
  );
}

export function fetchMatch(matchId: string, options: CallOptions = {}) {
  return readFound<ReconMatch>(
    `${R}/fetch_match`,
    { match_id: matchId },
    options,
  );
}

export function sessionMatches(
  sessionId: string,
  state: string | null = null,
  options: CallOptions = {},
) {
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

export function sessionOpenPayload(input: {
  bank_account_id: string;
  window_start: string;
  window_end: string;
  opening_balance: string;
  closing_balance: string;
  statement_reference?: string | null;
}): JsonRecord {
  return { ...input, statement_reference: input.statement_reference ?? null };
}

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
    enabled_rules: [
      "one_to_one",
      "partial_one_to_one",
      "one_to_many",
      "many_to_one",
    ],
  };
}

export function matchConfirmPayload(
  matchId: string,
  expectedVersion?: number | null,
): JsonRecord {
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

export function matchRejectPayload(
  matchId: string,
  reason: string | null,
): JsonRecord {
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

export function matchAllocations(
  m: Pick<ReconMatch, "allocations">,
): MatchAllocation[] {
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
      if (typeof o.id !== "string") return null;
      return {
        side: o.side === "right" ? "right" : "left",
        kind: typeof o.kind === "string" ? o.kind : "other",
        id: o.id,
        amount: typeof o.amount === "string" ? o.amount : "0.0000",
        currency: typeof o.currency === "string" ? o.currency : "",
      } as MatchAllocation;
    })
    .filter((a): a is MatchAllocation => a !== null);
}

export function rightAllocations(
  m: Pick<ReconMatch, "allocations">,
): MatchAllocation[] {
  return matchAllocations(m).filter((a) => a.side === "right");
}

export function matchNeedsDecision(state: string | null | undefined): boolean {
  return state === "PROPOSED" || state === "CONFIRMED";
}

export function sessionCloseReady(
  s: Pick<ReconSession, "status" | "lines_total" | "lines_resolved">,
): boolean {
  return (
    s.status === "OPEN" &&
    s.lines_total > 0 &&
    s.lines_resolved >= s.lines_total
  );
}
