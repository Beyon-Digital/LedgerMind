//! UX v2 money-in lane — the commercial + receivables v2 surface.
//!
//! Same conventions as `../../lib/finance.ts`: one scope resolution
//! (active tenant → entity → primary book), one paging loop, one
//! idempotency strategy (`commandWithRecovery` + content-derived keys).
//! Money is Monetary_String end-to-end — never a JS number, never
//! client-side arithmetic on financial values; document totals come from
//! document/read responses.

import {
  commandIdempotencyKey,
  sha256Hex,
  financeV2,
  financeV2Api,
  lineSetPayload,
  requestJson,
  taxV2Api,
  unwrapV2Read,
  type CallOptions,
  type DraftTaxPreview,
  type ExecutionResult,
  type JsonRecord,
  type JsonValue,
} from "@finops/api-client";

// ---------------------------------------------------------------------------
// Wire rows (reads/commercial.* + reads/receivables.* + reads/reporting.*)
// ---------------------------------------------------------------------------

export interface DocumentHeader {
  header_id: string;
  entity_id: string;
  kind: string; // INVOICE | BILL | QUOTE | CREDIT_NOTE | DEBIT_NOTE
  status: string; // DRAFT | ISSUED | VOIDED | FULFILLED ...
  party_id: string | null;
  book_id: string | null;
  series_id: string | null;
  document_number: string | null;
  temporary_ref: string;
  sequence_number: number | null;
  accounting_date: string | null;
  issue_date: string | null;
  due_date: string | null;
  currency: string;
  payment_terms_id: string | null;
  extended_total: string;
  discount_total: string;
  net_total: string;
  tax_total: string;
  gross_total: string;
  rounding_residual: string;
  memo: string;
  source_channel: string;
  issued_at: string | null;
  journal_id: string | null;
  row_version: number;
}

export interface DocumentLine {
  line_id: string;
  header_id: string;
  ordinal: number;
  description: string;
  catalog_item_id: string | null;
  quantity: string;
  unit_price: string;
  discount_percent: string;
  /** Server-computed at draft insert — authoritative, never recompute. */
  extended: string;
  line_discount: string;
  tax_base: string;
  net_amount: string;
  tax_amount: string;
  gross_amount: string;
  tax_code: string | null;
  tax_mode: string | null;
  uom_code: string | null;
  account_id: string | null;
  dimension_set_id: string | null;
  /** Where the line came from; a correction names the original's line here. */
  source_line_ref: string | null;
}

/** receivables OpenItem — one issued receivable waiting on money. */
export interface OpenItem {
  open_item_id: string;
  origin_header_id: string;
  party_id: string;
  book_id: string;
  document_number: string;
  currency: string;
  original_amount: string;
  posted_date: string;
  due_date: string;
  /** OPEN | SETTLED | WRITTEN_OFF | CLOSED */
  lifecycle: string;
  dispute_state: string;
  dispute_reason: string | null;
  promised_date: string | null;
  allocated_total: string;
  open_amount: string;
  settled_at: string | null;
  close_kind: string | null;
  row_version: number;
}

export interface AllocationEvent {
  allocation_id: string;
  open_item_id: string;
  settlement_id: string;
  seq: number;
  kind: string; // APPLY | REVERSE | ...
  amount: string;
  currency: string;
  accounting_date: string;
  payment_id: string | null;
  journal_id: string | null;
}

export interface SettlementSource {
  settlement_id: string;
  kind: string;
  source_ref: string;
  party_id: string;
  book_id: string | null;
  currency: string;
  declared_total: string;
  allocated_total: string;
  residual: string;
  accounting_date: string;
  journal_id: string | null;
  lifecycle: string;
}

export interface ScheduleRow {
  schedule_id: string;
  due_date: string;
  amount: string;
  early_discount_percent: string | null;
  early_discount_before: string | null;
  state: string;
}

/** `reads/commercial/list_contacts` row — v2 parties (with party_id)
 * UNION'd with unclaimed legacy contacts (party_id NULL). */
export interface CommercialContact {
  id: string;
  kind: string;
  name: string;
  email: string | null;
  phone: string | null;
  notes: string | null;
  is_active: boolean;
  party_id: string | null;
  row_version: string | null;
}

export interface EntityProfile {
  entity_id: string;
  display_name: string;
  functional_currency: string;
  primary_book_id: string | null;
}

/** `reporting/money_snapshot` figure — a server-computed money number with
 * a disclosed basis (`cash_position`, `ar_outstanding`, `ar_overdue`, …). */
export interface MoneyFigure {
  key: string;
  currency: string;
  amount: string;
}

export interface MoneySnapshot {
  as_of: string;
  figures: MoneyFigure[];
}

/** `reporting/ar_aging` row — one receivable open at `as_of`, with the
 * authoritative residual (never recompute from original − allocated). */
export interface AgingRow {
  open_item_id: string;
  party_id: string;
  document_number: string;
  book_id: string;
  currency: string;
  original_amount: string;
  allocated_as_of: string;
  residual_as_of: string;
  due_date: string;
  days_overdue: number;
  /** Wire `bucket` carries the bucket LABEL string ("CURRENT", "1-30", …). */
  bucket: string;
}

export interface AgingTotals {
  currency: string;
  bucket_totals: string[];
  item_count: number;
}

export interface AgingReport {
  as_of: string;
  bucket_labels: string[];
  rows: AgingRow[];
  totals: AgingTotals[];
  next_cursor: string | null;
  has_more: boolean;
}

interface ItemsPage<T> {
  items?: T[];
  next_cursor?: string | null;
}

const MAX_READ_PAGES = 25; // 50/page → 1.25k rows; honest bound for a screen list.
const READ_PAGE_SIZE = 50;

// ---------------------------------------------------------------------------
// Reads
// ---------------------------------------------------------------------------

/** Customer+party picker source: `reads/commercial/list_contacts`
 * (UNION of v2 parties with the role and unclaimed legacy contacts). Not yet
 * in the generated client — same path shape, raw requestJson. */
export async function listCommercialContacts(
  kind: "CUSTOMER" | "VENDOR",
  options: CallOptions = {},
): Promise<CommercialContact[]> {
  const contacts: CommercialContact[] = [];
  let cursor: string | undefined;
  for (let page = 0; page < MAX_READ_PAGES; page++) {
    const params = new URLSearchParams({ kind, limit: String(READ_PAGE_SIZE) });
    if (cursor) params.set("cursor", cursor);
    const res = unwrapV2Read<ItemsPage<CommercialContact>>(
      await requestJson<JsonValue>(
        `/api/v2/finance/reads/commercial/list_contacts?${params.toString()}`,
        {},
        options,
      ),
    );
    contacts.push(...(res.items ?? []));
    if (!res.next_cursor) break;
    cursor = res.next_cursor;
  }
  return contacts;
}

/** `reads/context/get_entity_profile` — functional currency + primary book. */
export async function getEntityProfile(
  options: CallOptions = {},
): Promise<EntityProfile | null> {
  return unwrapV2Read<EntityProfile | null>(
    await financeV2.reads.readContextGetEntityProfile({}, options),
  );
}

/** `reads/commercial/get_header` — the document head (frozen totals once
 * ISSUED; draft headers carry the spec fields and zero totals). */
export async function getDocumentHeader(
  headerId: string,
  options: CallOptions = {},
): Promise<DocumentHeader | null> {
  return unwrapV2Read<DocumentHeader | null>(
    await financeV2.reads.readCommercialGetHeader(
      { header_id: headerId },
      options,
    ),
  );
}

/** `reads/commercial/list_lines` — the document's lines with the
 * server-computed per-line tax/net/gross columns (single read, no paging). */
export async function listDocumentLines(
  headerId: string,
  options: CallOptions = {},
): Promise<DocumentLine[]> {
  const res = unwrapV2Read<ItemsPage<DocumentLine>>(
    await financeV2.reads.readCommercialListLines(
      { header_id: headerId },
      options,
    ),
  );
  return (res.items ?? []).sort((a, b) => a.ordinal - b.ordinal);
}

/** `reads/commercial/preview_totals` — what the books settled for each draft
 * line's tax, the candidates and other codes a person may choose, and whether
 * working it out again now would change it. Read-only. */
export async function getDraftTaxPreview(
  headerId: string,
  options: CallOptions = {},
): Promise<DraftTaxPreview> {
  return taxV2Api.draftTaxPreview(headerId, options);
}

/** `reads/receivables/list_open_items` — open receivables, keyset-paged. */
export async function listOpenItems(
  filter: {
    party_id?: string | null;
    lifecycle?: "OPEN" | "SETTLED" | "WRITTEN_OFF" | "CLOSED" | null;
  },
  options: CallOptions = {},
): Promise<OpenItem[]> {
  const items: OpenItem[] = [];
  let cursor: string | null = null;
  for (let page = 0; page < MAX_READ_PAGES; page++) {
    const res: ItemsPage<OpenItem> = unwrapV2Read<ItemsPage<OpenItem>>(
      await financeV2.reads.readReceivablesListOpenItems(
        {
          filter: {
            party_id: filter.party_id ?? null,
            // Generated RowsOpenItemFilter types the literal lowercase,
            // but OpenItemLifecycle::parse accepts only UPPERCASE — cast.
            lifecycle: (filter.lifecycle ?? null) as never,
            hold_state: null,
            cursor,
            limit: READ_PAGE_SIZE,
          },
        },
        options,
      ),
    );
    items.push(...(res.items ?? []));
    if (!res.next_cursor) break;
    cursor = res.next_cursor;
  }
  return items;
}

/** `reads/receivables/get_open_item` — the OpenItemDetail envelope
 * `{item, allocations, events}`; callers use `.item`. */
export async function getOpenItemDetail(
  openItemId: string,
  options: CallOptions = {},
): Promise<{ item: OpenItem; allocations: AllocationEvent[] } | null> {
  const res = unwrapV2Read<{
    item?: OpenItem;
    allocations?: AllocationEvent[];
  } | null>(
    await financeV2.reads.readReceivablesGetOpenItem(
      { open_item_id: openItemId },
      options,
    ),
  );
  if (!res?.item) return null;
  return { item: res.item, allocations: res.allocations ?? [] };
}

export async function getOpenItem(
  openItemId: string,
  options: CallOptions = {},
): Promise<OpenItem | null> {
  const detail = await getOpenItemDetail(openItemId, options);
  return detail?.item ?? null;
}

/** `reads/receivables/get_open_item_by_header` — the open item detail
 * (`{item, allocations, events}`) materialized for an issued invoice;
 * null while DRAFT or not yet materialized. */
export async function getOpenItemDetailByHeader(
  headerId: string,
  options: CallOptions = {},
): Promise<{ item: OpenItem; allocations: AllocationEvent[] } | null> {
  const res = unwrapV2Read<{
    item?: OpenItem;
    allocations?: AllocationEvent[];
  } | null>(
    await financeV2.reads.readReceivablesGetOpenItemByHeader(
      { origin_header_id: headerId },
      options,
    ),
  );
  if (!res?.item) return null;
  return { item: res.item, allocations: res.allocations ?? [] };
}

export async function getOpenItemByHeader(
  headerId: string,
  options: CallOptions = {},
): Promise<OpenItem | null> {
  const detail = await getOpenItemDetailByHeader(headerId, options);
  return detail?.item ?? null;
}

/** `reads/receivables/list_allocations_for_item` — allocations against one
 * open item (authoritative money-in history for an invoice). */
export async function listAllocationsForItem(
  openItemId: string,
  options: CallOptions = {},
): Promise<AllocationEvent[]> {
  const res = unwrapV2Read<ItemsPage<AllocationEvent>>(
    await financeV2.reads.readReceivablesListAllocationsForItem(
      { open_item_id: openItemId },
      options,
    ),
  );
  return res.items ?? [];
}

/** `reads/receivables/get_schedule` — the issued document's due-settlement
 * schedule row (null when absent — e.g. still a draft). */
export async function getSchedule(
  headerId: string,
  options: CallOptions = {},
): Promise<ScheduleRow | null> {
  return unwrapV2Read<ScheduleRow | null>(
    await financeV2.reads.readReceivablesGetSchedule(
      { header_id: headerId },
      options,
    ),
  );
}

/** `reads/receivables/get_settlement` — the settlement detail envelope:
 * the settlement source row plus its allocation legs (a recorded receipt
 * is a kind=RECEIPT settlement). */
export interface SettlementDetail {
  settlement: SettlementSource;
  allocations: AllocationEvent[];
}

export async function getSettlementDetail(
  settlementId: string,
  options: CallOptions = {},
): Promise<SettlementDetail | null> {
  const res = unwrapV2Read<SettlementDetail | null>(
    await financeV2.reads.readReceivablesGetSettlement(
      { settlement_id: settlementId },
      options,
    ),
  );
  return res;
}

/** `reads/reporting/money_snapshot` — the dashboard money projection;
 * per-currency `ar_outstanding`/`ar_overdue`/`cash_position` figures,
 * computed server-side under one snapshot. `as_of` = today. */
export async function getMoneySnapshot(
  bookId: string | null,
  currency: string | null,
  options: CallOptions = {},
): Promise<MoneySnapshot | null> {
  const spec = {
    as_of: new Date().toISOString().slice(0, 10),
    book_id: bookId,
    currency,
  };
  return unwrapV2Read<MoneySnapshot | null>(
    await financeV2.reads.readReportingMoneySnapshot({ spec }, options),
  );
}

/** `reads/reporting/ar_aging` — the "money coming in" list: open receivables
 * ordered by due date with server-folded residuals and per-currency bucket
 * totals. */
export async function arAging(
  input: {
    book_id: string | null;
    party_id?: string | null;
    currency?: string | null;
  },
  options: CallOptions = {},
): Promise<AgingReport> {
  const spec = {
    as_of: new Date().toISOString().slice(0, 10),
    party_id: input.party_id ?? null,
    book_id: input.book_id,
    currency: input.currency ?? null,
    bucket_days: null,
    limit: READ_PAGE_SIZE * MAX_READ_PAGES,
    cursor: null,
  };
  return unwrapV2Read<AgingReport>(
    await financeV2.reads.readReportingArAging({ spec }, options),
  );
}

/** `commandIdempotencyKey` emits `${scope}-${64-hex}` — which overflows the
 * backend's `idempotency_key` length cap (1..=128) once the scope is
 * `commercial.document.<long-op>:<tenant-uuid>` (129+). When the canonical
 * key fits it is used verbatim; when it doesn't, the full key is folded
 * into ONE digest while the operation name stays verbatim — still
 * deterministic per (scope, payload), still crash-persistent, and always
 * ≤128 chars. api-client's helper itself can't be changed from this lane. */
function laneKey(scope: string, payload: unknown): string {
  const full = commandIdempotencyKey(scope, payload);
  if (full.length <= 128) return full;
  const op = scope.split(":")[0] ?? "command";
  return `${op}-${sha256Hex(full)}`;
}

// ---------------------------------------------------------------------------
// Commands — all go through commandWithRecovery (same-key retry + recorded
// outcome lookup on transport failure; never a fresh key on a retry).
// ---------------------------------------------------------------------------

function scopeHeaders(
  bookId: string | null | undefined,
  options: CallOptions,
): CallOptions {
  if (!bookId) return options;
  return { ...options, headers: { "x-book-id": bookId, ...options.headers } };
}

function resultString(
  result: JsonValue | null | undefined,
  key: string,
): string | null {
  if (result && typeof result === "object" && !Array.isArray(result)) {
    const v = (result as JsonRecord)[key];
    if (typeof v === "string") return v;
  }
  return null;
}

/** `commercial.document.draft` → the recorded receipt's `header_id` /
 * `temporary_ref` / `row_version`. Throws on a failed receipt — callers
 * never show success on a non-SUCCEEDED state. */
export async function draftInvoice(
  tenantId: string,
  bookId: string,
  input: {
    /** Invoices unless said otherwise; quotes use the same form. */
    kind?: "INVOICE" | "QUOTE";
    party_id: string;
    currency: string;
    due_date: string | null;
    memo: string;
    source_channel: string;
    lines: { description: string; quantity: string; unit_price: string }[];
  },
  options: CallOptions = {},
): Promise<ExecutionResult> {
  const payload: JsonRecord = {
    kind: input.kind ?? "INVOICE",
    party_id: input.party_id,
    book_id: bookId,
    series_id: null,
    currency: input.currency,
    payment_terms_id: null,
    due_date: input.due_date,
    original_header_id: null,
    independent_credit_reason: null,
    doc_discount_percent: null,
    doc_discount_amount: null,
    memo: input.memo,
    source_channel: input.source_channel,
    lines: input.lines.map((line) => ({
      catalog_item_id: null,
      description: line.description,
      quantity: line.quantity,
      unit_price: line.unit_price,
      uom_code: null,
      discount_percent: null,
      tax_code: null,
      tax_mode: null,
      account_id: null,
      dimension_set_id: null,
      source_line_ref: null,
    })),
  };
  const key = laneKey(`commercial.document.draft:${tenantId}`, payload);
  return financeV2Api.commandWithRecovery(
    "commercial.document.draft",
    payload,
    key,
    scopeHeaders(bookId, options),
  );
}

/** `commercial.document.update` — edits a draft under expected_version. */
export async function updateInvoiceDraft(
  tenantId: string,
  input: {
    header_id: string;
    expected_version: number;
    party_id: string;
    currency: string;
    due_date: string | null;
    memo: string;
    lines: {
      description: string;
      quantity: string;
      unit_price: string;
      catalog_item_id?: string | null;
      uom_code?: string | null;
      /** What a stored line already carries (discount, tax mode, account,
       * dimension set, source reference and how its tax was settled), kept
       * so an edit of the words or amounts never drops it. */
      carried?: JsonRecord;
    }[];
  },
  bookId: string | null,
  options: CallOptions = {},
): Promise<ExecutionResult> {
  const payload: JsonRecord = {
    header_id: input.header_id,
    expected_version: input.expected_version,
    party_id: input.party_id,
    series_id: null,
    currency: input.currency,
    payment_terms_id: null,
    due_date: input.due_date,
    doc_discount_percent: null,
    doc_discount_amount: null,
    memo: input.memo,
    lines: input.lines.map((line) => ({
      catalog_item_id: line.catalog_item_id ?? null,
      description: line.description,
      quantity: line.quantity,
      unit_price: line.unit_price,
      uom_code: line.uom_code ?? null,
      discount_percent: null,
      tax_code: null,
      tax_mode: null,
      account_id: null,
      dimension_set_id: null,
      source_line_ref: null,
      ...line.carried,
    })),
  };
  const key = laneKey(`commercial.document.update:${tenantId}`, payload);
  return financeV2Api.commandWithRecovery(
    "commercial.document.update",
    payload,
    key,
    scopeHeaders(bookId, options),
  );
}

/** `commercial.document.update` with only a line set: a person picked a tax
 * code for an unresolved line. Every other line keeps what it carries, so the
 * save changes that one line's choice and nothing else. */
export async function saveLineTaxChoice(
  tenantId: string,
  input: {
    header_id: string;
    expected_version: number;
    lines: readonly DocumentLine[];
    preview: DraftTaxPreview;
    ordinal: number;
    code: string;
  },
  bookId: string | null,
  options: CallOptions = {},
): Promise<ExecutionResult> {
  const payload: JsonRecord = {
    header_id: input.header_id,
    expected_version: input.expected_version,
    lines: lineSetPayload(input.lines, input.preview, {
      ordinal: input.ordinal,
      choice: { kind: "code", code: input.code },
      reason: "",
    }),
  };
  const key = laneKey(`commercial.document.update:${tenantId}`, payload);
  return financeV2Api.commandWithRecovery(
    "commercial.document.update",
    payload,
    key,
    scopeHeaders(bookId, options),
  );
}

/** `commercial.document.discard` — drops a draft (design: discard on
 * abandon, drafts stay scoped to their entity/book). */
export async function discardInvoiceDraft(
  tenantId: string,
  headerId: string,
  expectedVersion: number,
  bookId: string | null,
  options: CallOptions = {},
): Promise<ExecutionResult> {
  const payload: JsonRecord = {
    header_id: headerId,
    expected_version: expectedVersion,
  };
  const key = laneKey(`commercial.document.discard:${tenantId}`, payload);
  return financeV2Api.commandWithRecovery(
    "commercial.document.discard",
    payload,
    key,
    scopeHeaders(bookId, options),
  );
}

/** `commercial.document.issue` — DRAFT → ISSUED; for invoices this also
 * materializes the receivable open item server-side. */
export async function issueInvoice(
  tenantId: string,
  input: {
    header_id: string;
    expected_version: number;
    book_id: string;
    accounting_date: string;
    issue_date?: string | null;
  },
  options: CallOptions = {},
): Promise<ExecutionResult> {
  const payload: JsonRecord = {
    header_id: input.header_id,
    expected_version: input.expected_version,
    series_id: null,
    book_id: input.book_id,
    accounting_date: input.accounting_date,
    issue_date: input.issue_date ?? null,
    approval_id: null,
    rate_version_id: null,
  };
  const key = laneKey(`commercial.document.issue:${tenantId}`, payload);
  return financeV2Api.commandWithRecovery(
    "commercial.document.issue",
    payload,
    key,
    scopeHeaders(input.book_id, options),
  );
}

/** `payments.receipt.record` — books the receipt AND allocates onto the
 * given open items in one command (`targets` = [{open_item_id, amount}]).
 * `funding_account_id` is the chart account the money lands in. */
export async function recordReceipt(
  tenantId: string,
  input: {
    source_ref: string;
    amount: string;
    currency: string;
    party_id: string;
    book_id: string;
    funding_account_id: string;
    accounting_date: string;
    targets: { open_item_id: string; amount: string }[];
  },
  options: CallOptions = {},
): Promise<ExecutionResult> {
  const payload: JsonRecord = {
    source_ref: input.source_ref,
    amount: input.amount,
    currency: input.currency,
    party_id: input.party_id,
    book_id: input.book_id,
    funding_account_id: input.funding_account_id,
    accounting_date: input.accounting_date,
    channel: "MANUAL",
    evidence_id: null,
    provider_source: null,
    beneficiary_id: null,
    targets: input.targets.map((t) => ({
      open_item_id: t.open_item_id,
      amount: t.amount,
    })),
  };
  const key = laneKey(`payments.receipt.record:${tenantId}`, payload);
  return financeV2Api.commandWithRecovery(
    "payments.receipt.record",
    payload,
    key,
    scopeHeaders(input.book_id, options),
  );
}

/** `commercial.party.create` — a minimal customer (name + optional email). */
export async function createCustomerParty(
  tenantId: string,
  input: { display_name: string; email?: string | null; notes?: string },
  options: CallOptions = {},
): Promise<ExecutionResult> {
  const payload: JsonRecord = {
    display_name: input.display_name,
    party_kind: "ORGANIZATION",
    external_ref: null,
    notes: input.notes ?? "",
    roles: ["CUSTOMER"],
    addresses: [],
    channels: input.email
      ? [
          {
            channel_key: "primary-email",
            channel: "EMAIL",
            channel_value: input.email,
            is_primary: true,
          },
        ]
      : [],
    tax_identities: [],
  };
  const key = laneKey(`commercial.party.create:${tenantId}`, payload);
  return financeV2Api.commandWithRecovery(
    "commercial.party.create",
    payload,
    key,
    options,
  );
}

// ---------------------------------------------------------------------------
// Receipt verdicts — the "no optimistic success" gate.
// ---------------------------------------------------------------------------

/** True iff the recorded receipt committed (SUCCEEDED). Anything else —
 * FAILED, REJECTED, missing — must surface as an error/recovery state,
 * never a success screen. */
export function receiptSucceeded(
  result: ExecutionResult | null | undefined,
): boolean {
  return result?.receipt?.state === "SUCCEEDED";
}

/** The human-readable failure line off a command receipt. */
export function receiptError(
  result: ExecutionResult | null | undefined,
): string {
  const receipt = result?.receipt;
  return (
    receipt?.error_reason ??
    receipt?.error_code ??
    "The command did not complete. Nothing was recorded — it is safe to try again."
  );
}

/** Fields the draft/issue receipts report in `result`. */
export function documentResultId(
  result: ExecutionResult | null | undefined,
): string | null {
  return resultString(result?.receipt?.result, "header_id");
}
export function issueResultNumber(
  result: ExecutionResult | null | undefined,
): string | null {
  return resultString(result?.receipt?.result, "document_number");
}

/** Fields the `payments.receipt.record` receipt reports in `result`:
 * payment_id / settlement_id / journal_id / allocations[]. */
export function receiptResultField(
  result: ExecutionResult | null | undefined,
  key: "payment_id" | "settlement_id" | "journal_id",
): string | null {
  return resultString(result?.receipt?.result, key);
}
