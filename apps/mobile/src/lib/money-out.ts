//! UX v2 money-out lane — v2 wire bindings for the documents/bill/evidence/
//! expense flows (design-map `flow.document`, `flow.expense`, `flow.offline`,
//! `flow.bill` up to bill-approved).
//!
//! Shapes come from the Rust rows (`apps/core/src/finance/*/types.rs` +
//! `api/v2/rows.rs`) — the generated spec types collapse same-named specs
//! across namespaces, so these interfaces are hand-written mirrors. Money is
//! `Monetary_String` end-to-end; nothing here parses or sums amounts.

import {
  ApiError,
  commandIdempotencyKey,
  financeV2,
  financeV2Api,
  requestJson,
  unwrapV2Read,
  type CallOptions,
  type ExecutionResult,
  type JsonRecord,
  type JsonValue,
} from "@finops/api-client";

/** Error code + message from a thrown request — lets screens match backend
 * error codes (e.g. OCR_MODELS_UNAVAILABLE) without parsing prose. */
export function getErrorDetail(error: unknown): string {
  if (error instanceof ApiError) return `${error.code ?? ""} ${error.message}`;
  return error instanceof Error ? error.message : String(error);
}

// ---------------------------------------------------------------------------
// Wire types — evidence / extraction (P09)
// ---------------------------------------------------------------------------

export interface EvidenceObject {
  evidence_id: string;
  entity_id: string;
  book_id: string | null;
  document_type: string;
  origin_channel: string;
  received_at: string | null;
  retention_class: string;
  source_media_object_id: string | null;
  source_bucket: string;
  source_object_key: string;
  checksum_sha256: string;
  source_owner_kind: string;
  source_owner_id: string;
  encryption_status: string;
  scan_status: string;
  detail: JsonValue;
  legal_hold: boolean;
  redacted_at: string | null;
  redaction_reason: string | null;
  created_by_kind: string;
  created_by_id: string;
  created_at: string | null;
  row_version: number;
}

export interface EvidenceVersion {
  version_id: string;
  evidence_id: string;
  entity_id: string;
  version_no: number;
  content_checksum: string;
  size_bytes: number | null;
  media_object_id: string | null;
  parser_name: string | null;
  parser_version: string | null;
  detail: JsonValue;
  created_by_kind: string;
  created_by_id: string;
  created_at: string | null;
}

export interface ExtractionRun {
  run_id: string;
  evidence_id: string;
  evidence_version_id: string;
  entity_id: string;
  parser_name: string;
  parser_version: string;
  model_name: string | null;
  model_version: string | null;
  status: string;
  extracted_fields: JsonValue;
  field_confidences: JsonValue;
  source_refs: JsonValue;
  warnings: JsonValue;
  corrected_fields: JsonValue | null;
  review_decision: string | null;
  reviewed_at: string | null;
  created_by_kind: string;
  created_by_id: string;
  created_at: string | null;
}

export interface EvidenceLink {
  link_id: string;
  evidence_id: string;
  entity_id: string;
  link_kind: string;
  target_kind: string;
  target_id: string;
  effect_index: number | null;
  status: string;
  asserted_by_kind: string;
  asserted_by_id: string;
  verified_by_kind: string | null;
  verified_by_id: string | null;
  verified_at: string | null;
  detail: JsonValue;
  created_at: string | null;
}

// ---------------------------------------------------------------------------
// Wire types — payables (P11)
// ---------------------------------------------------------------------------

export interface Bill {
  bill_id: string;
  entity_id: string;
  header_id: string;
  party_id: string;
  book_id: string | null;
  vendor_reference: string;
  vendor_ref_norm: string;
  ref_serial: number;
  vendor_invoice_date: string;
  received_channel: string;
  evidence_id: string | null;
  currency: string;
  declared_total: string;
  beneficiary_id: string | null;
  beneficiary_revision: number | null;
  lifecycle: string;
  duplicate_state: string;
  duplicate_work_item_id: string | null;
  duplicate_of_bill_id: string | null;
  approval_id: string | null;
  planned_accounting_date: string | null;
  request_nonce: number;
  document_number: string | null;
  issue_journal_id: string | null;
  snapshot_digest: string | null;
  open_item_id: string | null;
  event_seq: number;
  created_command_id: string;
  created_at: string | null;
  updated_at: string | null;
  row_version: number;
}

export interface BillEvent {
  event_id: string;
  entity_id: string;
  bill_id: string;
  seq: number;
  kind: string;
  detail: JsonValue;
  command_id: string;
  created_at: string | null;
}

export interface BillDetail {
  bill: Bill;
  events: BillEvent[];
}

export interface OpenItem {
  open_item_id: string;
  entity_id: string;
  origin_header_id: string;
  bill_id: string | null;
  party_id: string;
  book_id: string;
  document_number: string;
  currency: string;
  original_amount: string;
  posted_date: string;
  due_date: string;
  early_discount_percent: string | null;
  early_discount_before: string | null;
  control_account_id: string;
  control_account_number: string;
  issue_journal_id: string;
  snapshot_digest: string;
  beneficiary_id: string | null;
  beneficiary_revision: number | null;
  lifecycle: string;
  hold_state: string;
  hold_reason: string | null;
  allocated_total: string;
  open_amount: string;
  written_off_total: string;
  settled_at: string | null;
  created_at: string | null;
  row_version: number;
}

export interface ScheduleRow {
  schedule_id: string;
  due_date: string;
  amount: string;
  early_discount_percent: string | null;
  early_discount_before: string | null;
  state: string;
}

// ---------------------------------------------------------------------------
// Wire types — expenses (P12)
// ---------------------------------------------------------------------------

export interface ExpenseClaim {
  claim_id: string;
  entity_id: string;
  employee_party_id: string;
  book_id: string;
  claim_reference: string;
  claim_ref_norm: string;
  ref_serial: number;
  report_date: string;
  received_channel: string;
  currency: string;
  card_party_id: string | null;
  beneficiary_id: string | null;
  memo: string | null;
  line_count: number;
  personal_total: string;
  card_total: string;
  mileage_total: string;
  policy_set_name: string | null;
  policy_decision_id: string | null;
  policy_outcome: string | null;
  policy_revision: number | null;
  lifecycle: string;
  duplicate_state: string;
  duplicate_work_item_id: string | null;
  duplicate_of_claim_id: string | null;
  approval_id: string | null;
  employee_header_id: string | null;
  employee_document_number: string | null;
  employee_journal_id: string | null;
  employee_open_item_id: string | null;
  card_header_id: string | null;
  reimbursement_state: string | null;
  reimbursed_total: string | null;
  reimbursed_at: string | null;
  planned_accounting_date: string | null;
  request_nonce: number;
  event_seq: number;
  created_command_id: string;
  created_at: string | null;
  row_version: number;
}

export interface ClaimLine {
  line_id: string;
  entity_id: string;
  claim_id: string;
  ordinal: number;
  description: string;
  expense_date: string;
  category: string;
  paid_by: string;
  amount: string | null;
  quantity: string | null;
  rate_id: string | null;
  account_id: string | null;
  tax_code: string | null;
  row_version: number;
}

export interface ClaimReceipt {
  receipt_id: string;
  entity_id: string;
  claim_id: string;
  line_id: string | null;
  evidence_id: string | null;
  media_object_id: string | null;
  checksum_sha256: string | null;
  receipt_number: string | null;
  issued_date: string | null;
  amount: string | null;
  created_at: string | null;
}

export interface PolicyProfile {
  profile_id: string;
  entity_id: string;
  name: string;
  revision: number;
  status: string;
  description: string | null;
  activated_at: string | null;
  created_command_id: string;
  created_at: string | null;
  row_version: number;
}

export interface PolicyRate {
  rate_id: string;
  entity_id: string;
  profile_id: string;
  rate_kind: string;
  category: string | null;
  currency: string;
  rate: string;
  unit: string;
  effective_from: string;
  effective_to: string | null;
  row_version: number;
}

export interface EntityProfile {
  entity_id: string;
  display_name: string;
  legal_name: string;
  functional_currency: string;
  accounting_timezone: string;
  profile_kind: string;
  primary_book_id: string | null;
  migration_state: string;
  version: number;
}

// ---------------------------------------------------------------------------
// Reads (generated client + envelope unwrap; returns raw wire shapes)
// ---------------------------------------------------------------------------

const read = async <T>(p: Promise<unknown>): Promise<T> =>
  unwrapV2Read<T>(await p);

export const moneyOutReads = {
  entityProfile: (options: CallOptions = {}) =>
    read<EntityProfile>(
      financeV2.reads.readContextGetEntityProfile({}, options),
    ),

  // --- evidence ---
  listEvidenceObjects: (
    params: {
      document_type?: string;
      cursor?: string | null;
      limit?: number;
    } = {},
    options: CallOptions = {},
  ) =>
    read<{ objects: EvidenceObject[]; next_cursor: string | null }>(
      financeV2.reads.readEvidenceListObjects(
        {
          document_type: params.document_type ?? null,
          cursor: params.cursor ?? null,
          limit: params.limit ?? 50,
        },
        options,
      ),
    ),
  getEvidenceObject: (evidenceId: string, options: CallOptions = {}) =>
    read<EvidenceObject>(
      financeV2.reads.readEvidenceGetObject(
        { evidence_id: evidenceId },
        options,
      ),
    ),
  listEvidenceVersions: (evidenceId: string, options: CallOptions = {}) =>
    read<{ versions: EvidenceVersion[]; next_cursor: string | null }>(
      financeV2.reads.readEvidenceListVersions(
        { evidence_id: evidenceId },
        options,
      ),
    ),
  listExtractionRuns: (evidenceId: string, options: CallOptions = {}) =>
    read<{ runs: ExtractionRun[]; next_cursor: string | null }>(
      financeV2.reads.readEvidenceListExtractionRuns(
        { evidence_id: evidenceId },
        options,
      ),
    ),
  getExtractionRun: (runId: string, options: CallOptions = {}) =>
    read<ExtractionRun>(
      financeV2.reads.readEvidenceGetExtractionRun({ run_id: runId }, options),
    ),
  // NOTE: no REST read exposes evidence_links — `evidence/list_for_object`
  // routes to `extraction::list_for_object` (runs, not links). The detail
  // screen renders the designed "link traversal pending" state instead.

  // --- payables ---
  listBills: (
    filter: {
      party_id?: string;
      lifecycle?:
        | "received"
        | "submitted"
        | "approved"
        | "rejected"
        | "posted"
        | "cancelled"
        | "duplicate";
      cursor?: string;
      limit?: number;
    } = {},
    options: CallOptions = {},
  ) =>
    read<{ items: Bill[]; next_cursor: string | null }>(
      financeV2.reads.readPayablesListBills(
        {
          filter: {
            party_id: filter.party_id ?? null,
            // The generated type spells lowercase, but the backend
            // `BillLifecycle::parse` only accepts UPPERCASE tokens.
            lifecycle: filter.lifecycle ? filter.lifecycle.toUpperCase() : null,
            cursor: filter.cursor ?? null,
            limit: filter.limit ?? 50,
          },
        } as Parameters<typeof financeV2.reads.readPayablesListBills>[0],
        options,
      ),
    ),
  getBill: (billId: string, options: CallOptions = {}) =>
    read<BillDetail>(
      financeV2.reads.readPayablesGetBill({ bill_id: billId }, options),
    ),
  getCommercialHeader: (headerId: string, options: CallOptions = {}) =>
    read<JsonRecord>(
      financeV2.reads.readCommercialGetHeader({ header_id: headerId }, options),
    ),
  listBillEvents: (billId: string, options: CallOptions = {}) =>
    read<{ items: BillEvent[]; next_cursor: string | null }>(
      financeV2.reads.readPayablesListBillEvents({ bill_id: billId }, options),
    ),
  listDuplicateCandidates: (
    params: {
      party_id: string;
      currency: string;
      declared_total: string;
      vendor_invoice_date: string;
      window_days?: number;
      exclude_header_id?: string;
    },
    options: CallOptions = {},
  ) =>
    read<{ items: Bill[]; next_cursor: string | null }>(
      financeV2.reads.readPayablesListDuplicateCandidates(
        {
          party_id: params.party_id,
          currency: params.currency,
          declared_total: params.declared_total,
          vendor_invoice_date: params.vendor_invoice_date,
          window_days: params.window_days ?? 30,
          exclude_header_id: params.exclude_header_id,
        },
        options,
      ),
    ),
  getOpenItem: (openItemId: string, options: CallOptions = {}) =>
    read<OpenItem>(
      financeV2.reads.readPayablesGetOpenItem(
        { open_item_id: openItemId },
        options,
      ),
    ),
  getSchedule: (headerId: string, options: CallOptions = {}) =>
    read<ScheduleRow>(
      financeV2.reads.readPayablesGetSchedule({ header_id: headerId }, options),
    ),

  // --- expenses ---
  getClaim: (claimId: string, options: CallOptions = {}) =>
    read<ExpenseClaim>(
      financeV2.reads.readExpensesGetClaim({ claim_id: claimId }, options),
    ),
  listClaimLines: (claimId: string, options: CallOptions = {}) =>
    read<{ items: ClaimLine[]; next_cursor: string | null }>(
      financeV2.reads.readExpensesListLines({ claim_id: claimId }, options),
    ),
  listClaimReceipts: (claimId: string, options: CallOptions = {}) =>
    read<{ items: ClaimReceipt[]; next_cursor: string | null }>(
      financeV2.reads.readExpensesListReceipts({ claim_id: claimId }, options),
    ),
  activePolicyProfile: (options: CallOptions = {}) =>
    read<PolicyProfile>(financeV2.reads.readExpensesActiveProfile({}, options)),
  listPolicyRates: (profileId: string, options: CallOptions = {}) =>
    read<{ items: PolicyRate[]; next_cursor: string | null }>(
      financeV2.reads.readExpensesListRates({ profile_id: profileId }, options),
    ),

  /** Post-command status read (commands/read_receipt). */
  readReceipt: (
    operation: string,
    idempotencyKey: string,
    options: CallOptions = {},
  ) =>
    read<JsonRecord>(
      financeV2.reads.readCommandsReadReceipt(
        { operation, idempotency_key: idempotencyKey },
        options,
      ),
    ),
};

// ---------------------------------------------------------------------------
// Commands — `commandWithRecovery` everywhere (same-key retry then outcome
// lookup; a transport failure NEVER rotates the idempotency key).
// ---------------------------------------------------------------------------

/** RFC4122 v4 uuid without `crypto.randomUUID` (not guaranteed on Hermes). */
function uuid(): string {
  const bytes = new Uint8Array(16);
  for (let i = 0; i < 16; i++) bytes[i] = Math.floor(Math.random() * 256);
  bytes[6] = (bytes[6]! & 0x0f) | 0x40;
  bytes[8] = (bytes[8]! & 0x3f) | 0x80;
  const hex = Array.from(bytes, (b) => b.toString(16).padStart(2, "0"));
  return `${hex.slice(0, 4).join("")}-${hex.slice(4, 6).join("")}-${hex.slice(6, 8).join("")}-${hex.slice(8, 10).join("")}-${hex.slice(10, 16).join("")}`;
}

/** One idempotency key per user submit attempt — generated when the user
 * commits, held by the screen until success so retries replay. */
export function submissionKey(operation: string, payload: unknown): string {
  return commandIdempotencyKey(`ux2:${operation}`, { payload, nonce: uuid() });
}

const run = (
  operation: string,
  payload: JsonRecord,
  key: string,
  options: CallOptions = {},
): Promise<ExecutionResult & { recovered?: boolean }> =>
  financeV2Api.commandWithRecovery(operation, payload, key, options);

// --- evidence + extraction ---

export const registerEvidence = (
  input: {
    document_type: string;
    source_media_object_id: string;
    source_bucket: string;
    source_object_key: string;
    checksum_sha256: string;
    size_bytes: number;
    book_id?: string | null;
    detail?: JsonValue;
  },
  key: string,
  options: CallOptions = {},
) =>
  run(
    "evidence.register",
    {
      document_type: input.document_type,
      origin_channel: "WEB",
      retention_class: "ACCOUNTING",
      book_id: input.book_id ?? null,
      source_media_object_id: input.source_media_object_id,
      source_bucket: input.source_bucket,
      source_object_key: input.source_object_key,
      checksum_sha256: input.checksum_sha256,
      encryption_status: "UNKNOWN",
      detail: input.detail ?? {},
      size_bytes: input.size_bytes,
      version_media_object_id: input.source_media_object_id,
    },
    key,
    options,
  );

export const recordExtraction = (
  input: {
    evidence_version_id: string;
    parser_name: string;
    parser_version: string;
    status: "COMPLETED" | "PARTIAL" | "FAILED";
    extracted_fields: JsonValue;
    field_confidences?: JsonValue;
    warnings?: JsonValue;
    source_refs?: JsonValue;
  },
  key: string,
  options: CallOptions = {},
) =>
  run(
    "extraction.record",
    {
      evidence_version_id: input.evidence_version_id,
      parser_name: input.parser_name,
      parser_version: input.parser_version,
      status: input.status,
      extracted_fields: input.extracted_fields,
      field_confidences: input.field_confidences ?? {},
      source_refs: input.source_refs ?? {},
      warnings: input.warnings ?? [],
    },
    key,
    options,
  );

export const reviewExtraction = (
  runId: string,
  decision: "CONFIRMED" | "CORRECTED" | "REJECTED",
  correctedFields: JsonRecord | null,
  key: string,
  options: CallOptions = {},
) =>
  run(
    "extraction.review",
    { run_id: runId, decision, corrected_fields: correctedFields },
    key,
    options,
  );

export const verifyEvidenceLink = (
  linkId: string,
  key: string,
  options: CallOptions = {},
) => run("evidence.verify_link", { link_id: linkId }, key, options);

export const setEvidenceHold = (
  evidenceId: string,
  legalHold: boolean,
  expectedVersion: number,
  key: string,
  options: CallOptions = {},
) =>
  run(
    "evidence.set_hold",
    {
      evidence_id: evidenceId,
      legal_hold: legalHold,
      expected_version: expectedVersion,
    },
    key,
    options,
  );

export const redactEvidence = (
  evidenceId: string,
  reason: string,
  expectedVersion: number,
  key: string,
  options: CallOptions = {},
) =>
  run(
    "evidence.redact",
    { evidence_id: evidenceId, reason, expected_version: expectedVersion },
    key,
    options,
  );

// --- commercial document draft (the bill entry path) ---

export const draftBillDocument = (
  spec: {
    party_id: string;
    book_id: string;
    currency: string;
    due_date?: string | null;
    memo: string;
    lines: { description: string; quantity: string; unit_price: string }[];
  },
  key: string,
  options: CallOptions = {},
) =>
  run(
    "commercial.document.draft",
    {
      kind: "BILL",
      party_id: spec.party_id,
      book_id: spec.book_id,
      currency: spec.currency,
      due_date: spec.due_date ?? null,
      memo: spec.memo,
      source_channel: "WEB",
      lines: spec.lines.map((line) => ({
        description: line.description,
        quantity: line.quantity,
        unit_price: line.unit_price,
      })),
    },
    key,
    options,
  );

// --- payables bill lifecycle ---

export const registerBill = (
  spec: {
    header_id: string;
    vendor_reference: string;
    vendor_invoice_date: string;
    evidence_id?: string | null;
    beneficiary_id?: string | null;
  },
  key: string,
  options: CallOptions = {},
) =>
  run(
    "payables.bill.register",
    {
      header_id: spec.header_id,
      vendor_reference: spec.vendor_reference,
      vendor_invoice_date: spec.vendor_invoice_date,
      evidence_id: spec.evidence_id ?? null,
      beneficiary_id: spec.beneficiary_id ?? null,
      allow_ref_collision: false,
    },
    key,
    options,
  );

export const submitBill = (
  billId: string,
  accountingDate: string,
  key: string,
  options: CallOptions = {},
) =>
  run(
    "payables.bill.submit",
    { bill_id: billId, accounting_date: accountingDate },
    key,
    options,
  );

export const decideBill = (
  billId: string,
  decision: "APPROVE" | "REJECT",
  reason: string | null,
  key: string,
  options: CallOptions = {},
) =>
  run(
    "payables.bill.decide",
    { bill_id: billId, decision, reason },
    key,
    options,
  );

export const postBill = (
  spec: {
    bill_id: string;
    header_id: string;
    book_id: string;
    accounting_date: string;
    expected_version: number;
  },
  key: string,
  options: CallOptions = {},
) =>
  run(
    "payables.bill.post",
    {
      bill_id: spec.bill_id,
      header_id: spec.header_id,
      book_id: spec.book_id,
      accounting_date: spec.accounting_date,
      expected_version: spec.expected_version,
    },
    key,
    // Bound approvals pin the book via `x-book-id` (RequestSelection) —
    // the payload's book_id alone doesn't carry the posting scope.
    { ...options, headers: { "x-book-id": spec.book_id, ...options.headers } },
  );

export const cancelBill = (
  billId: string,
  reason: string,
  key: string,
  options: CallOptions = {},
) => run("payables.bill.cancel", { bill_id: billId, reason }, key, options);

export const resolveBillDuplicate = (
  billId: string,
  decision: "CONFIRM" | "LEGITIMATE",
  reason: string | null,
  key: string,
  options: CallOptions = {},
) =>
  run(
    "payables.bill.resolve_duplicate",
    { bill_id: billId, decision, reason },
    key,
    options,
  );

// --- expenses ---

export interface ClaimLineInput {
  description: string;
  expense_date: string;
  category: string;
  paid_by: "PERSONAL" | "COMPANY_CARD";
  amount?: string;
  quantity?: string;
  rate_kind?: "MILEAGE" | "PER_DIEM";
  account_id?: string;
  tax_code?: string;
}

export interface ClaimReceiptInput {
  line_ordinal?: number;
  evidence_id?: string;
  media_object_id?: string;
  checksum_sha256?: string;
  receipt_number?: string;
  issued_date?: string;
  amount?: string;
}

export const registerClaim = (
  spec: {
    employee_party_id: string;
    book_id: string;
    claim_reference: string;
    report_date: string;
    currency: string;
    card_party_id?: string | null;
    beneficiary_id?: string | null;
    memo?: string | null;
    lines: ClaimLineInput[];
    receipts: ClaimReceiptInput[];
  },
  key: string,
  options: CallOptions = {},
) =>
  run(
    "expenses.claim.register",
    {
      employee_party_id: spec.employee_party_id,
      book_id: spec.book_id,
      claim_reference: spec.claim_reference,
      report_date: spec.report_date,
      currency: spec.currency,
      card_party_id: spec.card_party_id ?? null,
      beneficiary_id: spec.beneficiary_id ?? null,
      received_channel: "PORTAL",
      memo: spec.memo ?? null,
      lines: spec.lines.map((line) => ({
        description: line.description,
        expense_date: line.expense_date,
        category: line.category,
        paid_by: line.paid_by,
        amount: line.amount ?? null,
        quantity: line.quantity ?? null,
        rate_kind: line.rate_kind ?? null,
        account_id: line.account_id ?? null,
        tax_code: line.tax_code ?? null,
      })),
      receipts: spec.receipts.map((receipt) => ({
        line_ordinal: receipt.line_ordinal ?? null,
        evidence_id: receipt.evidence_id ?? null,
        media_object_id: receipt.media_object_id ?? null,
        checksum_sha256: receipt.checksum_sha256 ?? null,
        receipt_number: receipt.receipt_number ?? null,
        issued_date: receipt.issued_date ?? null,
        amount: receipt.amount ?? null,
      })),
    },
    key,
    options,
  );

export const submitClaim = (
  claimId: string,
  policySetName: string,
  accountingDate: string,
  key: string,
  options: CallOptions = {},
) =>
  run(
    "expenses.claim.submit",
    {
      claim_id: claimId,
      policy_set_name: policySetName,
      accounting_date: accountingDate,
    },
    key,
    options,
  );

export const cancelClaim = (
  claimId: string,
  reason: string,
  key: string,
  options: CallOptions = {},
) => run("expenses.claim.cancel", { claim_id: claimId, reason }, key, options);

export const resolveClaimDuplicate = (
  claimId: string,
  resolution: "OVERRIDDEN" | "CONFIRMED",
  reason: string | null,
  key: string,
  options: CallOptions = {},
) =>
  run(
    "expenses.claim.resolve_duplicate",
    { claim_id: claimId, resolution, reason },
    key,
    options,
  );

// --- media OCR (v1 media surface — retained) ---

export interface MediaExtraction {
  object: { id: string; content_type: string; size_bytes: number };
  text: string;
  cached: boolean;
  engine: string;
}

/** `POST /api/v1/media/{id}/extract` — on-device OCR over the stored bytes.
 * Images only; 503 when the model bundle is absent, 415 for non-images —
 * callers render both as the designed "extraction unavailable" state. */
export async function extractMediaText(
  mediaId: string,
  options: CallOptions = {},
): Promise<MediaExtraction> {
  const res = await requestJson<{ extraction: MediaExtraction }>(
    `/api/v1/media/${encodeURIComponent(mediaId)}/extract`,
    { method: "POST", body: "{}" },
    options,
  );
  return res.extraction;
}
