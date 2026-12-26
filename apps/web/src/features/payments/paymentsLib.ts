//! Dependent-actions lane (UX v2.0.1 Phase 4) — payments wire surface.
//!
//! All commands post `POST /api/v2/finance/commands/<op>` with body
//! `{idempotency_key, payload}` through `commandWithRecovery`. Two contract
//! facts the generated client gets wrong, so this module posts flat
//! `JsonRecord` payloads instead of the generated `*Input` wrappers:
//!   1. Settlements specs decode FLAT off `payload` (no `{spec: …}` wrapper).
//!   2. Enum wire values are UPPER_SNAKE (connector "SANDBOX"/"LIVE",
//!      decision "APPROVE"/"REJECT") — the generated `"live"|"sandbox"`
//!      union 400s.
//! Money fields are Monetary_Strings end-to-end — rendered via MoneyText,
//! never arithmetic client-side.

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

import type { Attempt } from "../../lib/attempt";
import { routeCommandError } from "../common/RecoveryPages";
import { WIRE_WAY } from "../paying/paymentWords";

// ---------------------------------------------------------------------------
// Wire row types (mirroring api/v2/rows.rs RowJson shapes)
// ---------------------------------------------------------------------------

export interface PaymentTarget {
  open_item_id: string;
  amount: string;
}

export interface PaymentIntent {
  intent_id: string;
  party_id: string;
  book_id: string;
  currency: string;
  /** Null only for a payment made by hand. */
  beneficiary_id: string | null;
  beneficiary_revision: number | null;
  funding_account_id: string;
  value_date: string;
  connector: string;
  targets: JsonValue;
  total: string;
  intent_digest: string;
  approval_id: string | null;
  effect_id: string | null;
  payment_id: string | null;
  lifecycle: string;
  /** By hand only: how it was paid, and the person's own reference. */
  paid_by?: string | null;
  paid_reference?: string | null;
  event_seq: number;
  row_version: number;
}

export interface PaymentRecord {
  payment_id: string;
  kind: string;
  direction: string;
  party_id: string;
  book_id: string;
  currency: string;
  amount: string;
  accounting_date: string;
  funding_account_id: string | null;
  source_ref: string | null;
  channel: string;
  /** How it moved and the person's own reference, never our own codes or ids. */
  method?: string | null;
  reference?: string | null;
  provider_ref: string | null;
  provider_status: string | null;
  settlement_side: string | null;
  settlement_id: string | null;
  beneficiary_id: string | null;
  beneficiary_revision: number | null;
  intent_id: string | null;
  journal_id: string | null;
  unapplied_amount: string | null;
  lifecycle: string;
  row_version: number;
}

export interface ApprovalRow {
  approval_id: string;
  operation: string;
  bound_digest: string;
  source_kind: string | null;
  source_id: string | null;
  amount: string | null;
  currency: string | null;
  beneficiary_id: string | null;
  beneficiary_revision: number | null;
  approver_spec: JsonValue;
  expires_at: string | null;
  impact_preview: JsonValue;
  /** The readable change and the rule in words; the server adds both to an AI
   * approval it recorded and leaves them null or absent on any other. */
  readable?: JsonValue;
  rule?: JsonValue;
  requester: JsonValue;
  state: string;
  decided_at: string | null;
  decision_reason: string | null;
  row_version: number;
}

export interface DispatchRow {
  dispatch_id: string;
  connection_id: string;
  intent_id: string;
  effect_id: string;
  provider: string;
  provider_idempotency_key: string;
  provider_ref: string | null;
  amount: string;
  currency: string;
  party_id: string;
  beneficiary_id: string;
  beneficiary_revision: number;
  funding_account_id: string;
  book_id: string;
  value_date: string;
  targets: JsonValue;
  /** ACCEPTED | SUBMITTED | SETTLED | FAILED | REFUNDED | CHARGEBACK */
  state: string;
  reconciliation: string | null;
  payment_id: string | null;
  submission_attempts: number;
  created_at: string;
  updated_at: string;
}

export interface OpenItem {
  open_item_id: string;
  origin_header_id: string;
  bill_id: string | null;
  party_id: string;
  book_id: string;
  document_number: string;
  currency: string;
  original_amount: string;
  open_amount: string;
  posted_date: string;
  due_date: string;
  beneficiary_id: string | null;
  beneficiary_revision: number | null;
  lifecycle: string;
  hold_state: string;
  hold_reason: string | null;
  allocated_total: string;
}

export interface ContactRow {
  id: string;
  kind: string;
  name: string;
  email: string | null;
  phone: string | null;
  is_active: boolean;
  party_id: string | null;
}

export interface CashAccountRow {
  cash_account_id: string;
  cash_key: string;
  account_id: string;
  bank_account_id: string | null;
  role: string;
  currency: string;
  restricted_amount: string;
  status: string;
}

/** `payables/list_allocations_for_settlement` — the allocation events a
 * payment's settlement wrote (what got allocated to which open item). */
export interface AllocationEvent {
  allocation_id: string;
  open_item_id: string;
  settlement_id: string;
  seq: number;
  kind: string;
  amount: string;
  currency: string;
  accounting_date: string;
  payment_id: string | null;
  journal_id: string | null;
}

// ---------------------------------------------------------------------------
// Reads — enveloped `{ok,data}` via unwrapV2Read; generated client where it
// exists, raw path where the generated surface is stale (session_matches).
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

/** `wire::found` answers missing rows with a 404 `RESOURCE_NOT_FOUND` —
 * on detail surfaces "not yet there" (no dispatch yet, no payment yet) is
 * a state, not an error, so it folds to null. */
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

export function getPaymentIntent(
  intentId: string,
  options: CallOptions = {},
): Promise<PaymentIntent | null> {
  return readFound<PaymentIntent>(
    "/api/v2/finance/reads/settlements/get_intent",
    {
      intent_id: intentId,
    },
    options,
  );
}

export function getPaymentRecord(
  paymentId: string,
  options: CallOptions = {},
): Promise<PaymentRecord | null> {
  return readFound<PaymentRecord>(
    "/api/v2/finance/reads/settlements/get_payment",
    {
      payment_id: paymentId,
    },
    options,
  );
}

export function getApproval(
  approvalId: string,
  options: CallOptions = {},
): Promise<ApprovalRow | null> {
  return readFound<ApprovalRow>(
    "/api/v2/finance/reads/workflow/get_approval",
    {
      approval_id: approvalId,
    },
    options,
  );
}

export interface PagedItems<T> {
  items: T[];
  next_cursor: string | null;
}

/** `workflow/list_approvals` — `state` is the UPPER_SNAKE approval_state
 * enum variant (lower_snake 400s `unknown_variant`). */
export function listApprovals(
  state: "REQUESTED" | "APPROVED" | "REJECTED" | "EXPIRED" | "REVOKED",
  options: CallOptions = {},
): Promise<PagedItems<ApprovalRow>> {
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
      } as unknown as string,
    },
    book ? { ...options, headers: { "x-book-id": book, ...options.headers } } : options,
  );
}

/** `payables/get_open_item` — one bill's payable, for its number. */
export function getOpenItem(
  openItemId: string,
  bookId: string | null,
  options: CallOptions = {},
): Promise<OpenItem | null> {
  return readFound<OpenItem>(
    "/api/v2/finance/reads/payables/get_open_item",
    { open_item_id: openItemId },
    bookId ? { ...options, headers: { "x-book-id": bookId, ...options.headers } } : options,
  );
}

/** `commercial/list_contacts` — kind "VENDOR"|"CUSTOMER" — vendor picklist
 * for payment-prepare. */
export function listContacts(
  kind: "VENDOR" | "CUSTOMER",
  options: CallOptions = {},
): Promise<PagedItems<ContactRow>> {
  return readPath<PagedItems<ContactRow>>(
    "/api/v2/finance/reads/commercial/list_contacts",
    {
      kind,
      limit: 200,
    },
    options,
  );
}

export function listSettlementAllocations(
  settlementId: string,
  options: CallOptions = {},
): Promise<PagedItems<AllocationEvent>> {
  return readPath<PagedItems<AllocationEvent>>(
    "/api/v2/finance/reads/payables/list_allocations_for_settlement",
    { settlement_id: settlementId, limit: 200 },
    options,
  );
}

/** `treasury/list_cash_accounts` — ledger↔bank mappings for the active book
 * (funding_account_id candidates for payments.prepare; bank_account_id for
 * recon sessions). Book scope binds through `x-book-id` — the read 403s
 * `book_required` without it. The workspace's own bank accounts are listed
 * too: most workspaces declare none. */
export async function listCashAccounts(
  bookId: string | null = null,
  options: CallOptions = {},
): Promise<CashAccountRow[]> {
  return loadPayingAccounts<CashAccountRow>(
    readPath<{ cash_accounts?: CashAccountRow[] }>(
      "/api/v2/finance/reads/treasury/list_cash_accounts",
      {},
      bookId ? { ...options, headers: { "x-book-id": bookId, ...options.headers } } : options,
    ),
    readPath<{ items?: OwnBankAccount[] }>(
      "/api/v2/finance/reads/banking/list_accounts",
      {},
      options,
    ),
  );
}

// ---------------------------------------------------------------------------
// Commands — flat payloads + UPPER_SNAKE enums (see module header).
// ---------------------------------------------------------------------------

export interface CommandOutcome {
  receipt: CommandReceipt;
  result: JsonRecord;
  recovered?: boolean;
}

function receiptResult(receipt: CommandReceipt): JsonRecord {
  const r = receipt.result as unknown;
  return r && typeof r === "object" && !Array.isArray(r) ? (r as JsonRecord) : {};
}

export interface RunCommandOpts extends CallOptions {
  /** Book-scope header — commands bind the book via `x-book-id`. */
  bookId?: string | null;
  /** Deep-link the recovery surfaces return to. Defaults to the current path. */
  back?: string;
}

/** Run one v2 command under the screen's own idempotency key, with
 * disconnect recovery. PERIOD_CLOSED/OUTCOME_UNKNOWN route to the shared
 * recovery screens; every other failure rethrows for the caller to render
 * verbatim. */
export async function runV2Command(
  operation: string,
  payload: JsonRecord,
  /** The screen's own `Attempt`: the same payment prepared twice is two. */
  attempt: Attempt,
  opts: RunCommandOpts = {},
): Promise<CommandOutcome> {
  return attempt.hold({ operation, payload }, (key) => sendUnder(operation, payload, key, opts));
}

async function sendUnder(
  operation: string,
  payload: JsonRecord,
  key: string,
  opts: RunCommandOpts,
): Promise<CommandOutcome> {
  const headers = opts.bookId ? { "x-book-id": opts.bookId } : undefined;
  try {
    const res = await financeV2Api.commandWithRecovery(operation, payload, key, {
      ...opts,
      headers: { ...headers, ...opts.headers },
    });
    return { receipt: res.receipt, result: receiptResult(res.receipt), recovered: res.recovered };
  } catch (error) {
    routeCommandError(error, { operation, idempotencyKey: key, back: opts.back });
    throw error;
  }
}

// ---------------------------------------------------------------------------
// Pure helpers (unit-tested)
// ---------------------------------------------------------------------------

/** payments.prepare payload — flat spec fields, UPPER_SNAKE connector. */
export function preparePayload(input: {
  party_id: string;
  book_id: string;
  targets: PaymentTarget[];
  funding_account_id: string;
  value_date: string;
  /** Who a bank file pays, or how it is paid by hand: never both. */
  pay:
    | { way: "file"; beneficiary_id: string }
    | { way: "self"; paid_by: PaidBy; paid_reference: string | null };
  ttl_secs?: number | null;
}): JsonRecord {
  const { pay } = input;
  return {
    party_id: input.party_id,
    book_id: input.book_id,
    targets: input.targets.map((t) => ({ open_item_id: t.open_item_id, amount: t.amount })),
    funding_account_id: input.funding_account_id,
    value_date: input.value_date,
    connector: WIRE_WAY[pay.way],
    ...(pay.way === "file"
      ? { beneficiary_id: pay.beneficiary_id }
      : {
          paid_by: pay.paid_by,
          ...(pay.paid_reference ? { paid_reference: pay.paid_reference } : {}),
        }),
    ttl_secs: input.ttl_secs ?? null,
  };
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
  accountingDate: string,
  /** Given once, for a payment that has none yet. */
  reference: string | null = null,
): JsonRecord {
  return {
    intent_id: intentId,
    book_id: bookId,
    accounting_date: accountingDate,
    ...(reference ? { paid_reference: reference } : {}),
  };
}

/** Intent lifecycle → where the record sits in the three-role flow. */
export type IntentStage = "prepared" | "approved" | "filed" | "released" | "parked" | "closed";

export function intentStage(lifecycle: string | null | undefined): IntentStage {
  switch (lifecycle) {
    case "PREPARED":
      return "prepared";
    case "APPROVED":
      return "approved";
    case "RELEASED_TO_FILE":
      return "filed";
    case "RELEASED_SANDBOX":
    case "PAID":
      return "released";
    case "RELEASE_DISABLED":
      return "parked";
    default:
      return "closed"; // REJECTED / CANCELLED / FILE_RETURNED / unknown
  }
}

/** The approval a payments intent binds: `source_id` = intent_id. */
export function approvalTargetsIntent(approval: ApprovalRow, intentId: string): boolean {
  return approval.source_id === intentId;
}

/** Whether an approval row belongs to the payments flow. */
export function isPaymentApproval(
  approval: Pick<ApprovalRow, "operation" | "source_kind">,
): boolean {
  return approval.operation === "payments.release" || approval.source_kind === "payment_intents";
}

/** Server-verbatim error text for decision screens — never paraphrased. */
export function commandErrorText(error: unknown): string {
  if (error instanceof ApiError) return error.message;
  if (error instanceof Error) return error.message;
  return "The action did not complete.";
}

/** Extract a UUID out of a typed error reason such as
 * `session_already_open:<uuid>` — used to offer "open the existing session". */
export function extractUuid(text: string | null | undefined): string | null {
  const m = text?.match(
    /[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}/,
  );
  return m ? m[0] : null;
}

/** parse a targets array off the intent wire JSON. */
export function parseTargets(raw: JsonValue | undefined): PaymentTarget[] {
  if (!Array.isArray(raw)) return [];
  return raw
    .map((t) => {
      if (!t || typeof t !== "object") return null;
      const o = t as JsonRecord;
      const open_item_id = typeof o.open_item_id === "string" ? o.open_item_id : null;
      const amount = typeof o.amount === "string" ? o.amount : null;
      return open_item_id && amount ? { open_item_id, amount } : null;
    })
    .filter((t): t is PaymentTarget => t !== null);
}
