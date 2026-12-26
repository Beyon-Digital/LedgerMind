//! Typed read helpers for the expert workbenches (UX v2.0.1 expert-tools
//! lane) — thin wrappers over `financeV2.reads.*` + the v1 copilot delegates,
//! with row interfaces mirrored from `apps/core/src/api/v2/rows.rs`. Every
//! helper unwraps the `{ok,data}` read envelope via `unwrapV2Read`; callers
//! never see the envelope.

import type { CallOptions } from "@finops/api-client";
import { financeV2, financeV2Api, unwrapV2Read } from "@finops/api-client";

import { isMoneyString } from "@finops/api-client";
import type { JsonRecord, JsonValue } from "@finops/api-client";

// ---------------------------------------------------------------------------
// Shared row shapes (mirrored from apps/core/src/api/v2/rows.rs — Monetary_
// Strings stay strings; UUIDs render as strings)
// ---------------------------------------------------------------------------

/** `Paged<T>` wire shape (`{items, next_cursor}`) — generated Paged already
 * types this; keep a local alias so callers read `{ items }`. */
export interface WirePage<T> {
  items: T[];
  next_cursor: string | null;
}

export interface JournalEntryRow {
  id: string;
  book_id: string;
  entity_id: string;
  fiscal_period_id: string;
  head_seq: number;
  accounting_date: string;
  description: string;
  created_at: string;
  command_id?: string | null;
  reversal_of?: string | null;
  source_event_id?: string | null;
}

export interface JournalLineRow {
  id: string;
  journal_id: string;
  ordinal: number;
  account_id: string;
  account_number: string;
  dimension_set_id?: string | null;
  debit_amount: string;
  credit_amount: string;
  currency: string;
  functional_debit?: string | null;
  functional_credit?: string | null;
  functional_currency?: string | null;
  accounting_date?: string;
  tax_snapshot?: JsonValue | null;
}

export interface AuditEventRow {
  audit_id: string;
  command_id: string;
  operation: string;
  phase: string;
  outcome: string;
  state_before_digest: string | null;
  state_after_digest: string | null;
  payload_digest: string | null;
  error_code: string | null;
  error_reason: string | null;
  detail: JsonValue | null;
  principal_id: string;
  principal_kind: string;
  channel: string;
  idempotency_key: string;
  causation_id: string | null;
  correlation_id: string | null;
  claim_id: string | null;
  membership_id: string;
  book_id: string | null;
  entity_id: string;
  tenant_id: string;
  recorded_at: string;
}

export interface CommandEffectRow {
  effect_id: string;
  command_id: string;
  ordinal: number;
  effect_kind: string;
  effect_key: string;
  target: string;
  target_book_id: string | null;
  outcome: string;
  request_digest: string | null;
  result_ref: string | null;
  created_at: string;
}

export interface CommandReceiptRow {
  command_id: string;
  operation: string;
  contract_version: number;
  state: string;
  payload_digest: string;
  business_ids: JsonValue | null;
  result: JsonValue | null;
  error_code: string | null;
  error_reason: string | null;
  idempotency_key: string;
  causation_id: string | null;
  correlation_id: string | null;
  claim_id: string | null;
  principal_id: string;
  principal_kind: string;
  membership_id: string;
  book_id: string | null;
  entity_id: string;
  channel: string;
  created_at: string;
  completed_at: string | null;
}

export interface ApprovalRow {
  approval_id: string;
  entity_id: string;
  book_id: string | null;
  request_nonce: number;
  operation: string;
  contract_version: number;
  bound_digest: string;
  source_kind: string | null;
  source_id: string | null;
  source_version: number | null;
  amount: string | null;
  currency: string | null;
  beneficiary_id: string | null;
  beneficiary_revision: number | null;
  policy_versions: JsonValue | null;
  approver_spec: JsonValue | null;
  expires_at: string | null;
  impact_preview: JsonValue | null;
  requester: string;
  requester_membership_id: string;
  requester_auth_version: number;
  request_channel: string | null;
  proposal_ref: string | null;
  state: string;
  decided_at: string | null;
  decision_reason: string | null;
  consumed_command_id: string | null;
  work_item_id: string | null;
  evidence_id: string | null;
  created_at: string;
  updated_at: string;
  row_version: number;
}

export interface WorkItemRow {
  work_item_id: string;
  entity_id: string;
  book_id: string | null;
  item_type: string;
  source_kind: string | null;
  source_id: string | null;
  source_version: number | null;
  title_key: string;
  safe_parameters: JsonValue | null;
  reason_code: string | null;
  priority: number;
  due_at: string | null;
  queue: string;
  status: string;
  available_actions: JsonValue | null;
  blocked_reasons: JsonValue | null;
  evidence_refs: JsonValue | null;
  required: boolean;
  dedupe_key: string;
  claimed_by: string | null;
  lease_owner: string | null;
}

export interface PolicyDecisionRow {
  decision_id: string;
  entity_id: string;
  book_id: string | null;
  command_id: string | null;
  command_type: string;
  target: string;
  principal: string;
  principal_id: string;
  membership_id: string;
  channel: string;
  outcome: string;
  matched_rules: JsonValue | null;
  explanation: JsonValue | null;
  input_facts: JsonValue | null;
  input_hash: string | null;
  policy_set_id: string | null;
  policy_revision: number | null;
  contract_version: number;
  bound_digest?: string;
  capabilities?: JsonValue | null;
  scopes?: JsonValue | null;
  payload_digest?: string | null;
  authorization_version?: number;
  created_at: string;
}

export interface DeadLetterRow {
  dead_letter_id: string;
  dedupe_key: string;
  source_kind: string;
  source_id: string;
  reason_code: string;
  recorded_at: string;
  resolution: string | null;
  resolved_at: string | null;
  safe_detail: JsonValue | null;
  action_hints: JsonValue | null;
  entity_id: string;
}

export interface ControlDefinitionRow {
  control_id: string;
  control_key: string;
  name: string;
  description: string;
  severity: string;
  queue: string;
  required: boolean;
  enabled: boolean;
  owner: string | null;
  source_kind: string | null;
  policy_params: JsonValue | null;
  policy_revision: number | null;
  policy_effective_from: string | null;
  version: number;
}

export interface ControlEvaluationRow {
  evaluation_id?: string;
  control_key?: string;
  outcome?: string;
  detail?: JsonValue | null;
  evaluated_at?: string;
  [k: string]: JsonValue | undefined;
}

export interface ControlFindingRow {
  finding_id?: string;
  control_key?: string;
  state?: string;
  severity?: string;
  summary?: string;
  detail?: JsonValue | null;
  subject_kind?: string | null;
  subject_id?: string | null;
  opened_at?: string;
  [k: string]: JsonValue | undefined;
}

export interface StockBalanceRow {
  item_id: string;
  warehouse_id: string;
  location_id: string | null;
  entity_id: string;
  qty_physical: string;
  qty_reserved: string;
  unit_cost: string;
  value: string;
  last_movement_seq: number;
  row_version: number;
}

export interface StockMovementRow {
  movement_id: string;
  seq: number;
  item_id: string;
  warehouse_id: string;
  location_id: string | null;
  kind: string;
  adjustment_kind: string | null;
  qty_delta: string;
  qty_after: string;
  unit_cost: string;
  value_delta: string;
  value_after: string;
  book_id: string;
  journal_id: string | null;
  command_id: string | null;
  costing_policy_id: string | null;
  reservation_id: string | null;
  transfer_id: string | null;
  source_document_id: string | null;
  source_line_id: string | null;
  source_movement_id: string | null;
  accounting_date: string;
  created_at: string;
}

export interface ReservationRow {
  reservation_id: string;
  item_id: string;
  warehouse_id: string;
  location_id: string | null;
  entity_id: string;
  qty_initial: string;
  qty_outstanding: string;
  state: string;
  source_document_id: string | null;
  expires_on: string | null;
  created_at: string;
  updated_at: string;
  row_version: number;
}

export interface TransferRow {
  transfer_id: string;
  item_id: string;
  from_warehouse_id: string;
  to_warehouse_id: string;
  from_location_id: string | null;
  to_location_id: string | null;
  entity_id: string;
  qty_shipped: string;
  qty_received: string;
  qty_returned: string;
  unit_cost: string;
  value_shipped: string;
  value_received: string;
  state: string;
  source_document_id: string | null;
  costing_policy_id: string | null;
  dispatch_date: string | null;
  row_version: number;
}

export interface InventoryItemRow {
  item_id: string;
  entity_id: string;
  sku: string;
  name: string;
  base_uom: string;
  stock_policy: string;
  inventory_account_id: string | null;
  cogs_account_id: string | null;
  adjustment_account_id: string | null;
  lifecycle: string;
  created_at: string;
  updated_at: string;
  row_version: number;
}

export interface CostingPolicyRow {
  policy_id: string;
  entity_id: string;
  book_id: string;
  method: string;
  version: number;
  effective_from: string;
  is_active: boolean;
}

export interface CashPositionAccountRow {
  cash_account_id: string;
  cash_key: string;
  account_id: string;
  bank_account_id: string | null;
  role: string;
  currency: string;
  status: string;
  book_balance: string;
  book_balance_functional: string;
  bank_reported: string | null;
  restricted: string;
  available: string;
}

export interface CashPositionsRead {
  entity_id: string;
  book_id: string;
  as_of: string;
  functional_currency: string;
  read_at: string;
  snapshot: string;
  accounts: CashPositionAccountRow[];
  totals: {
    confirmed: { booked: string; restricted: string; available: string };
    scheduled: { inflows: string; outflows: string };
    expected: { inflows: string; outflows: string; overdue_in: string };
  };
  disclosures: string[];
  unconverted: JsonValue[];
  state_vocabulary?: JsonValue | null;
  source_status?: JsonValue | null;
}

export interface ForecastRunRow {
  forecast_run_id: string;
  kind: string;
  as_of: string;
  horizon_weeks: number;
  functional_currency: string;
  read_at: string;
  projection_digest: string;
  stale_sources: boolean;
  notes?: string | null;
  created_at: string;
}

export interface ForecastLineRow {
  week_index: number;
  week_start: string;
  week_end: string;
  measure: string;
  amount: string;
  currency: string;
  source_count: number;
  detail: JsonValue | null;
}

export interface ForecastDetail extends ForecastRunRow {
  lines: ForecastLineRow[];
  manifest: JsonValue | null;
}

export interface TreasurySuggestionRow {
  suggestion_id: string;
  entity_id: string;
  book_id: string;
  kind: string;
  status: string;
  forecast_run_id: string | null;
  party_id: string;
  beneficiary_id: string;
  funding_account_id: string;
  value_date: string;
  currency: string;
  targets: JsonValue | null;
  amount: string;
  rationale: JsonValue | null;
  cover_check: JsonValue | null;
  intent_id: string | null;
  approval_id: string | null;
  denial: JsonValue | null;
  note: string | null;
  row_version: number;
}

export interface TreasuryAccountRow {
  cash_account_id: string;
  cash_key: string;
  revision: number;
  account_id: string;
  bank_account_id: string | null;
  role: string;
  currency: string;
  restricted_amount: string;
  restricted_reason: string | null;
  status: string;
  created_by: string;
  created_at: string;
}

export interface ExtensionPackRow {
  pack_id: string;
  pack_version: string;
  kind: string;
  jurisdiction: string | null;
  display_name: string;
  manifest_hash: string;
  state: string;
  activated_scope: string | null;
  compat_min: number;
  compat_max: number;
  reviewed_by: string | null;
  reviewed_version: string | null;
  reviewed_at: string | null;
  evidence_ref: string | null;
  created_by: string;
  created_at: string;
  row_version: number;
  config_rows?: ExtensionConfigRow[];
  activations?: ExtensionActivationRow[];
}

export interface ExtensionConfigRow {
  row_key: string;
  row_kind: string;
  jurisdiction: string | null;
  effective_from: string;
  effective_to: string | null;
  payload: JsonValue | null;
  source_ref: string | null;
  reviewed_version: string | null;
}

export interface ExtensionActivationRow {
  activation_id: string;
  event: string;
  scope: string | null;
  as_of: string | null;
  level_ceiling: string | null;
  reviewed_by: string | null;
  reviewed_version: string | null;
  reviewed_at: string | null;
  evidence_ref: string | null;
  detail: JsonValue | null;
  command_id: string;
  created_by: string;
  created_at: string;
}

/** `consolidation/list_groups` page row — group record only; members,
 * mappings and rules load via `getConsolidationGroup`. */
export interface ConsolidationGroupSummary {
  cons_group_id: string;
  entity_id: string;
  code: string;
  name: string;
  reporting_currency: string;
  rate_version_id: string | null;
  rounding_account: string | null;
  status: string;
  next_group_seq: number;
  version: number;
}

export interface ConsolidationGroupRead {
  cons_group_id: string;
  code: string;
  name: string;
  status: string;
  reporting_currency: string;
  rate_version_id: string | null;
  rounding_account: string | null;
  version: number;
  members: ConsolidationMemberRow[];
  mappings: ConsolidationMappingRow[];
  elimination_rules: ConsolidationRuleRow[];
}

export interface ConsolidationMemberRow {
  member_id: string;
  cons_group_id?: string;
  source_entity_id: string;
  source_tenant_id: string;
  source_book_id: string;
  ownership_pct: string;
  effective_from: string;
  effective_to: string | null;
  included: boolean;
  status: string;
  authorized_by?: string;
  authorized_principal_kind?: string;
  authorized_membership_id: string;
  authorized_version: number;
  version: number;
  created_command_id?: string;
}

export interface ConsolidationMappingRow {
  cons_group_id?: string;
  source_entity_id: string;
  source_account_number: string;
  group_account_number: string;
  status?: string;
  version: number;
}

export interface ConsolidationRuleRow {
  rule_id: string;
  cons_group_id?: string;
  kind: string;
  due_to_group_account: string;
  due_from_group_account: string;
  status: string;
  created_by: string;
  reviewed_by: string | null;
  version: number;
}

export interface ConsolidationRunRow {
  run_id: string;
  cutoff_date: string;
  state: string;
  manifest_digest: string | null;
  source_count: number;
  journal_count: number;
  line_count: number;
  elimination_count: number;
  blockers: JsonValue | null;
}

export interface ConsolidationRunSourceRow {
  run_id: string;
  member_id: string;
  source_entity_id: string;
  source_tenant_id: string | null;
  source_book_id: string;
  status: string;
  reason: string | null;
  cutoff_date: string;
  head_seq: number | null;
  book_kind: string | null;
  book_lifecycle: string | null;
  book_version: number | null;
  book_currency: string | null;
  book_policy_version: string | null;
  entity_config_version: number | null;
  authorized_membership_id: string | null;
  authorized_version: number | null;
  mapping_digest: string | null;
  journals_read: number | null;
  lines_read: number | null;
  ic_rows_read: number | null;
  observed_at: string;
}

export interface ProjectRow {
  project_id: string;
  entity_id: string;
  book_id: string;
  code: string;
  name: string;
  customer_party_id: string | null;
  cost_center_id: string | null;
  default_rate_profile_id: string | null;
  dimension_set_id: string | null;
  currency: string;
  start_date: string | null;
  end_date: string | null;
  lifecycle: string;
  privacy: string | null;
  event_seq: number;
  created_command_id: string;
  created_at: string;
  updated_at: string;
  row_version: number;
}

export interface ProjectBudgetRow {
  budget_id: string;
  entity_id: string;
  project_id: string | null;
  book_id: string;
  name: string;
  currency: string;
  limit_amount: string;
  reserved: string;
  committed: string;
  accrued: string;
  invoiced: string;
  paid: string;
  released: string;
  enforcement: string;
  lifecycle: string;
  period_start: string | null;
  period_end: string | null;
  event_seq: number;
  created_command_id: string;
  created_at: string;
  updated_at: string;
  row_version: number;
}

export interface CostCenterRow {
  cost_center_id: string;
  entity_id: string;
  code: string;
  name: string;
  manager_id: string | null;
  lifecycle: string;
  created_command_id: string;
  created_at: string;
  row_version: number;
}

export interface WipEvaluationRow {
  evaluation_id: string;
  entity_id: string;
  project_id: string;
  policy_id: string | null;
  policy_version_no: number | null;
  kind: string;
  as_of: string;
  cost_total: string;
  billed_total: string;
  wip_amount: string;
  currency: string;
  approval_id: string | null;
  recognizes_evaluation_id: string | null;
  created_command_id: string;
  created_at: string;
}

/** `assets/list_schedules` page row — schedule record; its live version
 * loads via `getAssetScheduleCurrentVersion`. */
export interface AssetScheduleRow {
  schedule_id: string;
  entity_id: string;
  subject_kind: string;
  subject_id: string;
  source_kind: string;
  status: string;
  current_version: number;
  row_version: number;
}

export interface AssetScheduleVersionRow {
  schedule_version_id: string;
  schedule_id: string;
  entity_id: string;
  version: number;
  method: string;
  spec: JsonValue | null;
  spec_digest: string;
  effective_from: string;
  approval_id: string | null;
}

export interface AssetProfileRow {
  profile_id: string;
  entity_id: string;
  adapter: string;
  code: string;
  capabilities: JsonValue | null;
  status: string;
  row_version: number;
}

export interface ProcurementRequisitionRow {
  requisition_id: string;
  entity_id: string;
  book_id: string;
  budget_id: string | null;
  party_id: string | null;
  requester_id: string;
  requester_kind: string;
  lifecycle: string;
  currency: string;
  estimated_total: string;
  reserved_amount: string;
  needed_by: string | null;
  justification: string | null;
  converted_po_id: string | null;
  approval_id: string | null;
  request_nonce: number;
  event_seq: number;
  created_command_id: string;
  created_at: string;
  updated_at: string;
  row_version: number;
}

export interface ProcurementRequisitionLineRow {
  requisition_line_id: string;
  requisition_id: string;
  entity_id: string;
  seq: number;
  line_kind: string;
  description: string;
  catalog_item_id: string | null;
  uom_code: string | null;
  quantity: string;
  estimated_unit_price: string;
  account_id: string | null;
  dimension_set_id: string | null;
}

export interface ProcurementRequisitionEventRow {
  event_id: string;
  requisition_id: string;
  entity_id: string;
  seq: number;
  kind: string;
  detail: JsonValue | null;
  command_id: string;
  created_at: string;
}

export interface ProcurementRequisitionDetail {
  requisition: ProcurementRequisitionRow;
  lines: ProcurementRequisitionLineRow[];
  events: ProcurementRequisitionEventRow[];
}

export interface TemporalManifestRow {
  manifest_id?: string;
  kind?: string;
  book_id?: string | null;
  from?: string | null;
  to?: string | null;
  head_seq?: number | null;
  coverage_digest?: string | null;
  created_at?: string;
  [k: string]: JsonValue | undefined;
}

// ---------------------------------------------------------------------------
// Journals / posting
// ---------------------------------------------------------------------------

/** `core/journals` — keyset-paged committed journals, newest head first. */
export async function listJournals(
  bookId: string | undefined,
  cursor?: string,
  limit = 50,
  options: CallOptions = {},
): Promise<WirePage<JournalEntryRow>> {
  return unwrapV2Read<WirePage<JournalEntryRow>>(
    await financeV2Api.reads.journals(
      { book_id: bookId, cursor, limit },
      options,
    ),
  ) as WirePage<JournalEntryRow>;
}

/** `posting/get_journal` — one committed journal row. */
export async function getJournal(id: string, options: CallOptions = {}) {
  return unwrapV2Read<JournalEntryRow>(
    await financeV2.reads.readPostingGetJournal({ id }, options),
  );
}

/** `posting/journal_lines` — the journal's posted lines (Monetary_Strings). */
export async function listJournalLines(
  journalId: string,
  options: CallOptions = {},
): Promise<WirePage<JournalLineRow>> {
  return unwrapV2Read<WirePage<JournalLineRow>>(
    await financeV2.reads.readPostingJournalLines(
      { journal_id: journalId },
      options,
    ),
  ) as WirePage<JournalLineRow>;
}

// ---------------------------------------------------------------------------
// Commands / workflow / jobs (audit provenance)
// ---------------------------------------------------------------------------

export async function listCommandAudit(
  commandId: string,
  options: CallOptions = {},
): Promise<WirePage<AuditEventRow>> {
  return unwrapV2Read<WirePage<AuditEventRow>>(
    await financeV2.reads.readCommandsListAuditForCommand(
      { command_id: commandId },
      options,
    ),
  ) as WirePage<AuditEventRow>;
}

export async function listCommandEffects(
  commandId: string,
  options: CallOptions = {},
): Promise<WirePage<CommandEffectRow>> {
  return unwrapV2Read<WirePage<CommandEffectRow>>(
    await financeV2.reads.readCommandsListEffects(
      { command_id: commandId },
      options,
    ),
  ) as WirePage<CommandEffectRow>;
}

export async function getCommandReceipt(
  commandId: string,
  options: CallOptions = {},
): Promise<CommandReceiptRow | null> {
  return unwrapV2Read<CommandReceiptRow | null>(
    await financeV2.reads.readCommandsGetReceipt(
      { command_id: commandId },
      options,
    ),
  );
}

export async function listApprovals(
  state: string | null,
  limit = 50,
  options: CallOptions = {},
): Promise<WirePage<ApprovalRow>> {
  return unwrapV2Read<WirePage<ApprovalRow>>(
    await financeV2.reads.readWorkflowListApprovals(
      { state: (state ?? undefined) as never, limit },
      options,
    ),
  ) as WirePage<ApprovalRow>;
}

export async function getApproval(
  approvalId: string,
  options: CallOptions = {},
): Promise<ApprovalRow> {
  return unwrapV2Read<ApprovalRow>(
    await financeV2.reads.readWorkflowGetApproval(
      { approval_id: approvalId },
      options,
    ),
  );
}

export async function listWorkItems(
  params: { queue?: string; status?: string; limit?: number } = {},
  options: CallOptions = {},
): Promise<WirePage<WorkItemRow>> {
  return unwrapV2Read<WirePage<WorkItemRow>>(
    await financeV2.reads.readWorkflowListWorkItems(
      {
        queue: params.queue ?? null,
        status: (params.status ?? null) as never,
        limit: params.limit ?? 50,
      },
      options,
    ),
  ) as WirePage<WorkItemRow>;
}

export async function listPolicyDecisions(
  limit = 50,
  options: CallOptions = {},
): Promise<WirePage<PolicyDecisionRow>> {
  return unwrapV2Read<WirePage<PolicyDecisionRow>>(
    await financeV2.reads.readWorkflowListPolicyDecisions({ limit }, options),
  ) as WirePage<PolicyDecisionRow>;
}

export async function listDeadLetters(
  limit = 50,
  options: CallOptions = {},
): Promise<WirePage<DeadLetterRow>> {
  return unwrapV2Read<WirePage<DeadLetterRow>>(
    await financeV2.reads.readJobsListOpen({ limit }, options),
  ) as WirePage<DeadLetterRow>;
}

export async function listControlDefinitions(
  options: CallOptions = {},
): Promise<WirePage<ControlDefinitionRow>> {
  return unwrapV2Read<WirePage<ControlDefinitionRow>>(
    await financeV2.reads.readControlsListDefinitions({}, options),
  ) as WirePage<ControlDefinitionRow>;
}

export async function listControlEvaluations(
  controlKey: string | null,
  limit = 50,
  options: CallOptions = {},
): Promise<WirePage<ControlEvaluationRow>> {
  return unwrapV2Read<WirePage<ControlEvaluationRow>>(
    await financeV2.reads.readControlsListEvaluations(
      { control_key: controlKey, limit },
      options,
    ),
  ) as WirePage<ControlEvaluationRow>;
}

export async function listControlFindings(
  query: {
    state?: "open" | "acked" | "resolved";
    control_key?: string;
    limit?: number;
  } = {},
  options: CallOptions = {},
): Promise<WirePage<ControlFindingRow>> {
  return unwrapV2Read<WirePage<ControlFindingRow>>(
    await financeV2.reads.readControlsListFindings(
      {
        query: {
          state: query.state ?? null,
          control_key: query.control_key ?? null,
          limit: query.limit ?? 50,
        },
      },
      options,
    ),
  ) as WirePage<ControlFindingRow>;
}

// ---------------------------------------------------------------------------
// Inventory
// ---------------------------------------------------------------------------

export async function listStockBalances(
  params: { item_id?: string; warehouse_id?: string; limit?: number } = {},
  options: CallOptions = {},
): Promise<WirePage<StockBalanceRow>> {
  return unwrapV2Read<WirePage<StockBalanceRow>>(
    await financeV2.reads.readInventoryListBalances(
      {
        item_id: params.item_id ?? null,
        warehouse_id: params.warehouse_id ?? null,
        limit: params.limit ?? 100,
      },
      options,
    ),
  ) as WirePage<StockBalanceRow>;
}

export async function listStockMovements(
  params: { item_id?: string; warehouse_id?: string; limit?: number } = {},
  options: CallOptions = {},
): Promise<WirePage<StockMovementRow>> {
  return unwrapV2Read<WirePage<StockMovementRow>>(
    await financeV2.reads.readInventoryListMovements(
      {
        item_id: params.item_id,
        warehouse_id: params.warehouse_id ?? null,
        limit: params.limit ?? 100,
      },
      options,
    ),
  ) as WirePage<StockMovementRow>;
}

export async function listReservations(
  params: { item_id?: string; state?: string; limit?: number } = {},
  options: CallOptions = {},
): Promise<WirePage<ReservationRow>> {
  return unwrapV2Read<WirePage<ReservationRow>>(
    await financeV2.reads.readInventoryListReservations(
      {
        item_id: params.item_id ?? null,
        warehouse_id: null,
        state: (params.state ?? null) as never,
        limit: params.limit ?? 100,
      },
      options,
    ),
  ) as WirePage<ReservationRow>;
}

export async function listTransfers(
  params: { item_id?: string; state?: string; limit?: number } = {},
  options: CallOptions = {},
): Promise<WirePage<TransferRow>> {
  return unwrapV2Read<WirePage<TransferRow>>(
    await financeV2.reads.readInventoryListTransfers(
      {
        item_id: params.item_id ?? null,
        state: (params.state ?? null) as never,
        limit: params.limit ?? 100,
      },
      options,
    ),
  ) as WirePage<TransferRow>;
}

export async function getInventoryItem(
  itemId: string,
  options: CallOptions = {},
): Promise<InventoryItemRow> {
  return unwrapV2Read<InventoryItemRow>(
    await financeV2.reads.readInventoryGetItem({ item_id: itemId }, options),
  );
}

export async function getStockBalance(
  params: { item_id?: string; warehouse_id?: string; location_id?: string },
  options: CallOptions = {},
): Promise<JsonRecord> {
  return unwrapV2Read<JsonRecord>(
    await financeV2.reads.readInventoryGetBalance(
      {
        item_id: params.item_id,
        warehouse_id: params.warehouse_id,
        location_id: params.location_id,
      },
      options,
    ),
  );
}

/** `inventory/active_costing_policy` — null when no policy is active. */
export async function getActiveCostingPolicy(
  bookId: string,
  entityId?: string,
  options: CallOptions = {},
): Promise<CostingPolicyRow | null> {
  return unwrapV2Read<CostingPolicyRow | null>(
    await financeV2.reads.readInventoryActiveCostingPolicy(
      { book_id: bookId, entity_id: entityId },
      options,
    ),
  );
}

// ---------------------------------------------------------------------------
// Treasury ("cash ahead")
// ---------------------------------------------------------------------------

export async function getCashPositions(
  params: { book_id?: string; entity_id?: string } = {},
  options: CallOptions = {},
): Promise<CashPositionsRead> {
  return unwrapV2Read<CashPositionsRead>(
    await financeV2.reads.readTreasuryCashPositions(
      { book_id: params.book_id, entity_id: params.entity_id },
      options,
    ),
  );
}

/** These treasury reads take their book ONLY from the `x-book-id` header; a
 * `book_id` in the query is ignored, and without the header the server answers
 * 403 `book_required`. */
function inBook(
  bookId: string | null | undefined,
  options: CallOptions,
): CallOptions {
  return {
    ...options,
    headers: { ...(bookId ? { "x-book-id": bookId } : {}), ...options.headers },
  };
}

export async function listForecastRuns(
  bookId: string | null | undefined,
  limit = 20,
  options: CallOptions = {},
): Promise<ForecastRunRow[]> {
  const res = unwrapV2Read<{ runs?: ForecastRunRow[] }>(
    await financeV2.reads.readTreasuryListForecastRuns(
      { limit },
      inBook(bookId, options),
    ),
  );
  return res.runs ?? [];
}

export async function getForecast(
  forecastRunId: string,
  options: CallOptions = {},
): Promise<ForecastDetail> {
  return unwrapV2Read<ForecastDetail>(
    await financeV2.reads.readTreasuryGetForecast(
      { forecast_run_id: forecastRunId },
      options,
    ),
  );
}

export async function listTreasurySuggestions(
  bookId: string | null | undefined,
  params: { status?: string; limit?: number } = {},
  options: CallOptions = {},
): Promise<TreasurySuggestionRow[]> {
  const res = unwrapV2Read<{ suggestions?: TreasurySuggestionRow[] }>(
    await financeV2.reads.readTreasuryListSuggestions(
      { status: (params.status ?? null) as never, limit: params.limit ?? 50 },
      inBook(bookId, options),
    ),
  );
  return res.suggestions ?? [];
}

export async function listCashAccounts(
  bookId: string | null | undefined,
  options: CallOptions = {},
): Promise<TreasuryAccountRow[]> {
  const res = unwrapV2Read<{ cash_accounts?: TreasuryAccountRow[] }>(
    await financeV2.reads.readTreasuryListCashAccounts(
      {},
      inBook(bookId, options),
    ),
  );
  return res.cash_accounts ?? [];
}

export async function listScenarioEvaluations(
  bookId: string | null | undefined,
  limit = 20,
  options: CallOptions = {},
): Promise<JsonRecord[]> {
  const res = unwrapV2Read<{ evaluations?: JsonRecord[] }>(
    await financeV2.reads.readTreasuryListScenarioEvaluations(
      { limit },
      inBook(bookId, options),
    ),
  );
  return res.evaluations ?? [];
}

// ---------------------------------------------------------------------------
// Extensions (tax packs)
// ---------------------------------------------------------------------------

export async function listExtensionPacks(
  options: CallOptions = {},
): Promise<WirePage<ExtensionPackRow>> {
  return unwrapV2Read<WirePage<ExtensionPackRow>>(
    await financeV2.reads.readExtensionsListPacks({}, options),
  ) as WirePage<ExtensionPackRow>;
}

export async function getExtensionPack(
  packId: string,
  packVersion: string,
  options: CallOptions = {},
): Promise<ExtensionPackRow> {
  return unwrapV2Read<ExtensionPackRow>(
    await financeV2.reads.readExtensionsGetPack(
      { pack_id: packId, pack_version: packVersion },
      options,
    ),
  );
}

export async function listPackActivations(
  packId: string,
  packVersion: string,
  options: CallOptions = {},
): Promise<ExtensionActivationRow[]> {
  const page = unwrapV2Read<WirePage<ExtensionActivationRow>>(
    await financeV2.reads.readExtensionsListActivations(
      { pack_id: packId, pack_version: packVersion },
      options,
    ),
  ) as WirePage<ExtensionActivationRow>;
  return page.items ?? [];
}

// ---------------------------------------------------------------------------
// Consolidation (group reporting)
// ---------------------------------------------------------------------------

export async function listConsolidationGroups(
  options: CallOptions = {},
): Promise<WirePage<ConsolidationGroupSummary>> {
  const page = await financeV2Api.reads.listConsolidationGroups({}, options);
  return {
    ...page,
    items: page.items as unknown as ConsolidationGroupSummary[],
  };
}

export async function getConsolidationGroup(
  consGroupId: string,
  options: CallOptions = {},
): Promise<ConsolidationGroupRead> {
  return unwrapV2Read<ConsolidationGroupRead>(
    await financeV2.reads.readConsolidationGetGroup(
      { cons_group_id: consGroupId },
      options,
    ),
  );
}

export async function listConsolidationRuns(
  consGroupId: string,
  options: CallOptions = {},
): Promise<ConsolidationRunRow[]> {
  const res = unwrapV2Read<{ runs?: ConsolidationRunRow[] }>(
    await financeV2.reads.readConsolidationListRuns(
      { cons_group_id: consGroupId },
      options,
    ),
  );
  return res.runs ?? [];
}

export async function listRunSources(
  runId: string,
  options: CallOptions = {},
): Promise<ConsolidationRunSourceRow[]> {
  const page = unwrapV2Read<WirePage<ConsolidationRunSourceRow>>(
    await financeV2.reads.readConsolidationListRunSources(
      { run_id: runId },
      options,
    ),
  ) as WirePage<ConsolidationRunSourceRow>;
  return page.items ?? [];
}

export async function listConsolidationMembers(
  consGroupId: string,
  options: CallOptions = {},
): Promise<WirePage<ConsolidationMemberRow>> {
  return unwrapV2Read<WirePage<ConsolidationMemberRow>>(
    await financeV2.reads.readConsolidationListMembers(
      { cons_group_id: consGroupId },
      options,
    ),
  ) as WirePage<ConsolidationMemberRow>;
}

// ---------------------------------------------------------------------------
// Projects / assets / procurement
// ---------------------------------------------------------------------------

export async function getProject(
  projectId: string,
  options: CallOptions = {},
): Promise<ProjectRow> {
  return unwrapV2Read<ProjectRow>(
    await financeV2.reads.readProjectsGetProject(
      { project_id: projectId },
      options,
    ),
  );
}

export async function getCostCenterByCode(
  code: string,
  options: CallOptions = {},
): Promise<CostCenterRow | null> {
  return unwrapV2Read<CostCenterRow | null>(
    await financeV2.reads.readProjectsGetCostCenterByCode({ code }, options),
  );
}

export async function getProjectBudget(
  budgetId: string,
  options: CallOptions = {},
): Promise<ProjectBudgetRow> {
  return unwrapV2Read<ProjectBudgetRow>(
    await financeV2.reads.readProjectsGetBudget(
      { budget_id: budgetId },
      options,
    ),
  );
}

export async function getWipEvaluation(
  evaluationId: string,
  options: CallOptions = {},
): Promise<WipEvaluationRow> {
  return unwrapV2Read<WipEvaluationRow>(
    await financeV2.reads.readProjectsGetWipEvaluation(
      { evaluation_id: evaluationId },
      options,
    ),
  );
}

export async function listAssetSchedules(
  options: CallOptions = {},
): Promise<WirePage<AssetScheduleRow>> {
  const page = await financeV2Api.reads.listAssetSchedules({}, options);
  return { ...page, items: page.items as unknown as AssetScheduleRow[] };
}

export async function listLeaseProfiles(
  options: CallOptions = {},
): Promise<WirePage<AssetProfileRow>> {
  const page = await financeV2Api.reads.listLeaseProfiles({}, options);
  return { ...page, items: page.items as unknown as AssetProfileRow[] };
}

export async function getAssetScheduleCurrentVersion(
  scheduleId: string,
  options: CallOptions = {},
): Promise<AssetScheduleVersionRow> {
  return unwrapV2Read<AssetScheduleVersionRow>(
    await financeV2.reads.readAssetsCurrentVersion(
      { schedule_id: scheduleId },
      options,
    ),
  );
}

export async function getAssetProfile(
  profileId: string,
  options: CallOptions = {},
): Promise<AssetProfileRow> {
  return unwrapV2Read<AssetProfileRow>(
    await financeV2.reads.readAssetsGetProfile(
      { profile_id: profileId },
      options,
    ),
  );
}

export async function listRequisitions(
  options: CallOptions = {},
): Promise<WirePage<ProcurementRequisitionRow>> {
  const page = await financeV2Api.reads.listRequisitions({}, options);
  return {
    ...page,
    items: page.items as unknown as ProcurementRequisitionRow[],
  };
}

export async function getRequisition(
  requisitionId: string,
  options: CallOptions = {},
): Promise<ProcurementRequisitionDetail> {
  return unwrapV2Read<ProcurementRequisitionDetail>(
    await financeV2.reads.readProcurementGetRequisition(
      { requisition_id: requisitionId },
      options,
    ),
  );
}

/** `procurement.requisition.create` — the "request a purchase" command. */
export async function createRequisition(
  spec: {
    book_id?: string | null;
    currency: string;
    needed_by?: string | null;
    justification?: string | null;
    lines: {
      line_kind: string;
      description: string;
      catalog_item_id?: string | null;
      uom_code?: string | null;
      quantity: string;
      estimated_unit_price: string;
      account_id?: string | null;
      dimension_set_id?: string | null;
    }[];
  },
  idempotencyKey: string,
  options: CallOptions = {},
) {
  // The command decoder reads the spec fields directly off `payload`
  // (`decode_requisitioncreatespec_v(c.payload)` in specs.rs) — do NOT wrap
  // in `{spec: …}` the way the generated client's input type suggests.
  return financeV2Api.commandWithRecovery(
    "procurement.requisition.create",
    spec as unknown as JsonRecord,
    idempotencyKey,
    options,
  );
}

// ---------------------------------------------------------------------------
// Copilot automations (retained v1 delegate + workflow provenance)
// ---------------------------------------------------------------------------

export interface AutomationJobRow {
  job_id?: string;
  automation_id?: string;
  kind?: string;
  state?: string;
  scheduled_for?: string | null;
  started_at?: string | null;
  finished_at?: string | null;
  detail?: JsonValue | null;
  [k: string]: JsonValue | undefined;
}

export async function getAutomation(
  automationId: string,
  options: CallOptions = {},
): Promise<JsonRecord> {
  return unwrapV2Read<JsonRecord>(
    await financeV2.reads.readCopilotGetAutomation(
      { automation_id: automationId },
      options,
    ),
  );
}

export async function listAutomationJobs(
  automationId: string,
  options: CallOptions = {},
): Promise<WirePage<AutomationJobRow>> {
  return unwrapV2Read<WirePage<AutomationJobRow>>(
    await financeV2.reads.readCopilotAutomationJobs(
      { automation_id: automationId },
      options,
    ),
  ) as WirePage<AutomationJobRow>;
}

// ---------------------------------------------------------------------------
// Books (scope selector) + fiscal periods (period selector)
// ---------------------------------------------------------------------------

export interface BookOption {
  id: string;
  code: string;
  name: string;
  kind: string;
  lifecycle: string;
}

export async function listBookOptions(
  options: CallOptions = {},
): Promise<BookOption[]> {
  const res = await financeV2Api.reads.books(options);
  return (res.items ?? []).map((b) => ({
    id: b.id,
    code: b.code,
    name: b.name,
    kind: b.kind,
    lifecycle: b.lifecycle,
  }));
}

// ---------------------------------------------------------------------------
// Display helpers (native mirror of apps/web features/workbench/helpers.ts)
// ---------------------------------------------------------------------------

export const INVALID_MONEY_MARKER = "—";

/** Monetary_String → verbatim display; anything else renders "—". */
export function displayMoney(value: string | null | undefined): string {
  const trimmed = (value ?? "").trim();
  return isMoneyString(trimmed) ? trimmed : INVALID_MONEY_MARKER;
}

/** Compact "Oct 5, 2026" date for wire timestamps/dates. Date-only
 * values are wire dates — rendered in UTC so they never shift a day back. */
export function fmtDate(value: string | null | undefined): string {
  if (!value) return "—";
  const dateOnly = value.length === 10;
  const d = new Date(dateOnly ? `${value}T00:00:00Z` : value);
  if (Number.isNaN(d.getTime())) return value;
  return d.toLocaleDateString("en-US", {
    month: "short",
    day: "numeric",
    year: "numeric",
    ...(dateOnly ? { timeZone: "UTC" } : {}),
  });
}

/** Compact "Oct 5 · 14:32" timestamp. */
export function fmtDateTime(value: string | null | undefined): string {
  if (!value) return "—";
  const d = new Date(value);
  if (Number.isNaN(d.getTime())) return value;
  const date = d.toLocaleDateString("en-US", {
    month: "short",
    day: "numeric",
  });
  const time = d.toLocaleTimeString("en-US", {
    hour: "2-digit",
    minute: "2-digit",
    hour12: false,
  });
  return `${date} · ${time}`;
}

/** Truncated UUID for dense rows — first 8 chars. */
export function shortId(value: string | null | undefined): string {
  if (!value) return "—";
  return value.length > 10 ? value.slice(0, 8) : value;
}

/** snake_case/SCREAMING_SNAKE → Title Case for status columns. */
export function titleCase(value: string | null | undefined): string {
  if (!value) return "—";
  return value
    .replace(/_/g, " ")
    .toLowerCase()
    .replace(/\b\w/g, (c) => c.toUpperCase());
}

/** Status → Badge tone — conservative: only terminal states get color. */
export function statusTone(
  value: string | null | undefined,
): "success" | "danger" | "warning" | "neutral" | "accent" {
  const v = (value ?? "").toUpperCase();
  if (
    [
      "ACTIVE",
      "APPROVED",
      "RESOLVED",
      "COMMITTED",
      "COMPLETED",
      "POSTED",
      "ACTIVATED",
      "READY",
      "INCLUDED",
    ].includes(v)
  )
    return "success";
  if (
    [
      "REJECTED",
      "FAILED",
      "CANCELLED",
      "EXPIRED",
      "BLOCKED",
      "STALE",
      "DENIED",
    ].includes(v)
  )
    return "danger";
  if (
    [
      "PENDING",
      "REQUESTED",
      "IN_PROGRESS",
      "OPEN",
      "SUSPENDED",
      "DRAFT",
      "REGISTERED",
      "PARTIAL",
      "ACKED",
    ].includes(v)
  )
    return "warning";
  return "neutral";
}

/** Money-ish wire value → display string (— when not a Monetary_String). */
export function money(value: unknown): string {
  return typeof value === "string" && isMoneyString(value.trim())
    ? displayMoney(value)
    : "—";
}

/** First non-empty string, else the dash marker. */
export function pick(...values: (string | null | undefined)[]): string {
  for (const v of values) if (v) return v;
  return "—";
}
