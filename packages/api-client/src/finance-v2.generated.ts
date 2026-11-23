//! AUTO-GENERATED — HC04 typed finance-v2 client (generator output).
//!
//! Every operation is an explicit typed method over the `/api/v2/finance/*`
//! surface — there is no unbounded generic executor on the server side and
//! none here either. Idempotency keys are supplied BY THE CALLER and are
//! never rotated implicitly: on a network error or timeout the caller must
//! retry with the SAME key or use `commandWithRecovery`, which looks the
//! outcome up server-side by (operation, key) instead of re-posting.

import { requestJson } from "./http";
import type { CallOptions } from "./http";

export type JsonValue =
  | null
  | boolean
  | number
  | string
  | JsonValue[]
  | { [k: string]: JsonValue };
export type JsonRecord = { [k: string]: JsonValue };
/** Exact 4-fractional-digit decimal string — never a binary float. */
export type MoneyString = string;
export type UuidString = string;

export interface CommandEnvelope {
  idempotency_key: string;
  payload: JsonRecord;
}

export interface CommandReceipt {
  command_id: UuidString;
  operation: string;
  contract_version: number;
  idempotency_key: string;
  payload_digest: string;
  principal_kind: string;
  principal_id: UuidString;
  membership_id: UuidString | null;
  entity_id: UuidString;
  book_id: UuidString | null;
  claim_id: UuidString | null;
  channel: string;
  state: string;
  result: JsonValue | null;
  error_code: string | null;
  error_reason: string | null;
  business_ids: JsonRecord;
  correlation_id: string | null;
  causation_id: string | null;
  created_at: string | null;
  completed_at: string | null;
}

export interface CommandEffect {
  effect_id: UuidString;
  command_id: UuidString;
  ordinal: number;
  effect_kind: string;
  effect_key: string;
  target_book_id: UuidString | null;
  target: string | null;
  request_digest: string;
  outcome: string;
  result_ref: string | null;
  created_at: string | null;
}

export interface ExecutionResult {
  receipt: CommandReceipt;
  effects: CommandEffect[];
}

export interface Paged<T> {
  items: T[];
  next_cursor: string | null;
}

export interface OutcomeLookup {
  found: boolean;
  status: string;
  receipt?: CommandReceipt | null;
  effects?: CommandEffect[];
}

export interface CapabilityEntry {
  operation: string;
  contract_version: number;
  required_capabilities: string[];
  claim_required: boolean;
  approval_bound: boolean;
  internal: boolean;
  available: boolean;
  unavailable_reason: string | null;
  missing_capabilities: string[];
}

export interface CapabilitiesReport {
  scope: { tenant_id: string; entity_id: string; organization_id: string; role: string; book_id: string | null };
  operations: CapabilityEntry[];
}

/** Query params of generated read methods are encoded through this. */
function qs(params: JsonRecord | undefined): string {
  if (!params) return "";
  const p = new URLSearchParams();
  for (const [k, v] of Object.entries(params)) {
    if (v === undefined || v === null) continue;
    p.set(k, Array.isArray(v) ? v.join(",") : typeof v === "object" ? JSON.stringify(v) : String(v));
  }
  const s = p.toString();
  return s ? `?${s}` : "";
}

export interface CopilotAgentAutomationActivateInput {
  automation_id: UuidString;
  expect_version: number;
}
export interface CopilotAgentAutomationCancelInput {
  automation_id: UuidString;
  expect_version: number;
}
export interface CopilotAgentAutomationDisableInput {
  automation_id: UuidString;
  expect_version: number;
}
export interface CopilotAgentAutomationImportInput {
  definition_id: UuidString;
  profile_id: string;
  worker_principal_id: UuidString;
  book_id: UuidString | null;
}
export interface CopilotAgentAutomationRegisterInput {
  new: NewAutomation;
}
export interface CopilotAgentAutomationSuspendInput {
  automation_id: UuidString;
  expect_version: number;
}
export interface CopilotAgentEvalDatasetRegisterInput {
  new: NewEvalDataset;
}
export interface CopilotAgentEvalRunQueueInput {
  new: NewEvalRun;
}
export interface CopilotAgentMemoryRecordInput {
  input: NewMemoryNote;
}
export interface CopilotAgentMemoryForgetInput {
  evidence_id: string;
  expected_version: number;
}
export interface AssetsAssetsAssetCapitalizeInput {
  spec: CapitalizeSpec;
}
export interface AssetsAssetsAssetDisposeInput {
  spec: DisposeSpec;
}
export interface AssetsAssetsAssetImpairInput {
  spec: ImpairSpec;
}
export interface AssetsAssetsAssetRegisterInput {
  spec: AssetRegisterSpec;
}
export interface AssetsAssetsDeferralRegisterInput {
  spec: DeferralSpec;
}
export interface AssetsAssetsDeferralSettleInput {
  spec: SettleSpec;
}
export interface AssetsAssetsLeaseActivateInput {
  spec: LeaseActivateSpec;
}
export interface AssetsAssetsLeaseProfileCreateInput {
  spec: LeaseProfileSpec;
}
export interface AssetsAssetsLeaseProfileEnableInput {
  spec: LeaseProfileEnableSpec;
}
export interface AssetsAssetsLeaseRegisterInput {
  spec: LeaseSpec;
}
export interface AssetsAssetsOccurrencePostInput {
  spec: OccurrencePostSpec;
}
export interface AssetsAssetsOccurrencePostDueInput {
  spec: PostDueSpec;
}
export interface AssetsAssetsScheduleReviseInput {
  spec: ReviseSpec;
}
export interface BankingBankingAccountOpenInput {
  spec: BankAccountSpec;
}
export interface BankingBankingAccountUpdateInput {
  spec: BankAccountUpdateSpec;
}
export interface BankingBankingImportCommitInput {
  import_id: UuidString;
}
export interface BankingBankingImportParseInput {
  import_id: UuidString;
}
export interface BankingBankingImportStageInput {
  spec: ImportStageSpec;
}
export interface BooksBooksAdjustmentPostInput {
  spec: TypesAdjustmentSpec;
}
export interface BooksBooksBatchPostInput {
  spec: BatchSpec;
}
export interface BooksBooksInitializeInput {
  spec: InitializeSpec;
}
export interface BooksBooksMapActivateInput {
  spec: MapActivateSpec;
}
export interface BooksBooksMapCreateInput {
  spec: TreatmentMapSpec;
}
export interface BooksBooksSecondaryCreateInput {
  spec: SecondaryBookSpec;
}
export interface CloseCloseDefinitionActivateInput {
  definition_id: UuidString;
  to: "draft" | "active" | "retired";
  expected_version: number;
}
export interface CloseCloseDefinitionCreateInput {
  spec: DefinitionCreateSpec;
}
export interface CloseCloseDefinitionRetireInput {
  definition_id: UuidString;
  to: "draft" | "active" | "retired";
  expected_version: number;
}
export interface CloseCloseDefinitionReviseInput {
  spec: DefinitionReviseSpec;
}
export interface CloseCloseEvidenceAttachInput {
  run_id: UuidString;
  evidence_id: UuidString;
  check_key: string | null;
}
export interface CloseClosePeriodCommitInput {
  run_id: UuidString;
  to_state: string;
  expected_version: number;
  waiver_note: string | null;
}
export interface CloseClosePeriodReopenInput {
  fiscal_period_id: UuidString;
  reason: string;
  expected_version: number;
  approval_id: UuidString;
}
export interface CloseCloseReadinessEvaluateInput {
  run_id: UuidString;
  expected_version: number;
}
export interface CloseCloseRunOpenInput {
  definition_id: UuidString;
  fiscal_period_id: UuidString;
}
export interface CloseCloseSignoffRecordInput {
  run_id: UuidString;
  snapshot_id: UuidString;
  role: string;
  note: string | null;
}
export interface CommercialCommercialAccountRoleMapInput {
  spec: AccountRoleSpec;
}
export interface CommercialCommercialBeneficiaryRegisterInput {
  spec: BeneficiarySpec;
}
export interface CommercialCommercialBeneficiaryReviseInput {
  spec: BeneficiaryRevisionSpec;
}
export interface CommercialCommercialCatalogUpsertInput {
  spec: CatalogItemSpec;
}
export interface CommercialCommercialContactMapInput {
  spec: ContactMapSpec;
}
export interface CommercialCommercialContactsImportInput {
  spec: ImportSpec;
}
export interface CommercialCommercialDocumentCancelReplaceInput {
  spec: CancelReplaceSpec;
}
export interface CommercialCommercialDocumentCorrectInput {
  spec: CorrectSpec;
}
export interface CommercialCommercialDocumentDiscardInput {
  spec: DiscardSpec;
}
export interface CommercialCommercialDocumentDraftInput {
  spec: DraftSpec;
}
export interface CommercialCommercialDocumentFulfillInput {
  spec: FulfillSpec;
}
export interface CommercialCommercialDocumentIssueInput {
  spec: DocumentsIssueSpec;
}
export interface CommercialCommercialDocumentUpdateInput {
  spec: UpdateDraftSpec;
}
export interface CommercialCommercialDocumentVoidInput {
  spec: DocumentsVoidSpec;
}
export interface CommercialCommercialDocumentSeriesUpsertInput {
  spec: SeriesUpsertSpec;
}
export interface CommercialCommercialPartyCreateInput {
  spec: PartyCreateSpec;
}
export interface CommercialCommercialPartyUpdateInput {
  spec: PartyUpdateSpec;
}
export interface CommercialCommercialTermsUpsertInput {
  spec: TermsSpec;
}
export interface ConsolidationConsolidationEliminationRuleCreateInput {
  spec: EliminationRuleCreateSpec;
}
export interface ConsolidationConsolidationEliminationRuleRetireInput {
  rule_id: UuidString;
}
export interface ConsolidationConsolidationEliminationRuleReviewInput {
  rule_id: UuidString;
}
export interface ConsolidationConsolidationGroupActivateInput {
  cons_group_id: UuidString;
}
export interface ConsolidationConsolidationGroupArchiveInput {
  cons_group_id: UuidString;
}
export interface ConsolidationConsolidationGroupCreateInput {
  spec: GroupCreateSpec;
}
export interface ConsolidationConsolidationMappingPutInput {
  spec: MappingPutSpec;
}
export interface ConsolidationConsolidationMappingRetireInput {
  cons_group_id: UuidString;
  source_entity_id: UuidString;
  source_account_number: string;
}
export interface ConsolidationConsolidationMemberAddInput {
  spec: MemberAddSpec;
}
export interface ConsolidationConsolidationMemberRemoveInput {
  member_id: UuidString;
}
export interface ConsolidationConsolidationMemberUpdateInput {
  spec: MemberUpdateSpec;
}
export interface ConsolidationConsolidationRunExecuteInput {
  spec: RunExecuteSpec;
}
export interface ControlsControlsAlertsAcknowledgeInput {
  spec: AcknowledgeSpec;
}
export interface ControlsControlsDefinitionsRegisterInput {
  spec: TypesRegisterSpec;
}
export interface ControlsControlsEvaluateInput {
  spec: EvaluateSpec;
}
export interface ControlsControlsSeedInput {
  // no payload fields
}
export interface SettlementsCorrectionsCreditApplyInput {
  spec: CreditApplySpec;
}
export interface SettlementsCorrectionsCreditUnwindInput {
  spec: CreditUnwindSpec;
}
export interface SettlementsCorrectionsPaymentCorrectInput {
  spec: PaymentCorrectSpec;
}
export interface SettlementsCorrectionsPaymentReverseInput {
  spec: PaymentReverseSpec;
}
export interface SettlementsCorrectionsRefundApplyInput {
  spec: RefundApplySpec;
}
export interface IntegrationsDocumentDeliveryDispatchInput {
  spec: DocumentDeliveryDispatchSpec;
}
export interface IntegrationsDocumentDeliveryRequeueInput {
  spec: RequeueSpec;
}
export interface EvidenceEvidenceAppendVersionInput {
  input: AppendVersionInput;
}
export interface EvidenceEvidenceInboundSenderAddInput {
  address: string;
}
export interface EvidenceEvidenceInboundSenderRemoveInput {
  address: string;
}
export type EvidenceEvidenceInboundRouteRotateInput = Record<string, never>;
export interface EvidenceEvidenceLinkInput {
  input: LinkInput;
}
export interface EvidenceEvidenceRedactInput {
  input: RedactInput;
}
export interface EvidenceEvidenceRegisterInput {
  input: RecordDocumentInput;
}
export interface EvidenceEvidenceSetHoldInput {
  input: SetHoldInput;
}
export interface EvidenceEvidenceVerifyLinkInput {
  input: VerifyLinkInput;
}
export interface ExpensesExpensesCardClearInput {
  spec: CardClearSpec;
}
export interface ExpensesExpensesClaimCancelInput {
  spec: TypesCancelSpec;
}
export interface ExpensesExpensesClaimDecideInput {
  spec: TypesDecideSpec;
}
export interface ExpensesExpensesClaimPostInput {
  spec: TypesPostSpec;
}
export interface ExpensesExpensesClaimRegisterInput {
  spec: TypesRegisterSpec;
}
export interface ExpensesExpensesClaimResolveDuplicateInput {
  spec: TypesResolveDuplicateSpec;
}
export interface ExpensesExpensesClaimSubmitInput {
  spec: TypesSubmitSpec;
}
export interface ExpensesExpensesClaimSyncInput {
  spec: SyncSpec;
}
export interface ExpensesExpensesClaimVoidInput {
  spec: DocumentsVoidSpec;
}
export interface ExpensesExpensesPolicyActivateInput {
  spec: PolicyActivateSpec;
}
export interface ExpensesExpensesPolicyUpsertInput {
  spec: PolicyUpsertSpec;
}
export interface ExtensionsExtensionsConfigAppendInput {
  spec: AppendConfigSpec;
}
export interface ExtensionsExtensionsConfigReviewInput {
  spec: ReviewConfigSpec;
}
export interface ExtensionsExtensionsPacksActivateInput {
  spec: TypesActivateSpec;
}
export interface ExtensionsExtensionsPacksRegisterInput {
  spec: TypesRegisterSpec;
}
export interface ExtensionsExtensionsPacksSuspendInput {
  spec: SuspendSpec;
}
export interface EvidenceExtractionRecordInput {
  input: RecordExtractionInput;
}
export interface EvidenceExtractionReviewInput {
  input: ReviewExtractionInput;
}
export interface FxFxAllocationReverseInput {
  spec: FxReverseSpec;
}
export interface FxFxPaymentRecordInput {
  spec: FxRecordSpec;
}
export interface FxFxRatesManualInput {
  spec: ManualRateSpec;
}
export interface FxFxRatesPublishInput {
  spec: RatePublishSpec;
}
export interface FxFxReceiptRecordInput {
  spec: FxRecordSpec;
}
export interface FxFxRevaluationReverseInput {
  spec: ReversalSpec;
}
export interface FxFxRevaluationRunInput {
  spec: RevaluationSpec;
}
export interface FxFxUnappliedApplyInput {
  spec: FxUnappliedSpec;
}
export interface IntercompanyIntercompanyCounterpartAcceptInput {
  correlation_id: string;
  intent_digest: string;
  approval_id: UuidString;
}
export interface IntercompanyIntercompanyCounterpartRejectInput {
  correlation_id: string;
  intent_digest: string;
  approval_id: UuidString;
}
export interface IntercompanyIntercompanyOperationCommitInput {
  correlation_id: string;
}
export interface IntercompanyIntercompanyOperationCompensateInput {
  correlation_id: string;
}
export interface IntercompanyIntercompanyOperationCompensationRequiredInput {
  correlation_id: string;
  failure_code: string;
}
export interface IntercompanyIntercompanyOperationPrepareInput {
  spec: TypesPrepareSpec;
}
export interface IntercompanyIntercompanyOperationReconcileInput {
  correlation_id: string;
}
export interface InventoryInventoryAdjustInput {
  spec: TypesAdjustmentSpec;
}
export interface InventoryInventoryCostingPolicySetInput {
  spec: CostingPolicySetSpec;
}
export interface InventoryInventoryIssueInput {
  spec: DocumentsIssueSpec;
}
export interface InventoryInventoryItemCreateInput {
  spec: ItemCreateSpec;
}
export interface InventoryInventoryItemUpdateInput {
  spec: ItemUpdateSpec;
}
export interface InventoryInventoryLocationCreateInput {
  spec: LocationCreateSpec;
}
export interface InventoryInventoryReceiptInput {
  spec: ReceiptSpec;
}
export interface InventoryInventoryReplenishmentSetInput {
  item_id: UuidString;
  warehouse_id: UuidString;
  /** The version read; 0 when no rule exists yet. */
  expected_version: number;
  /** Remove the rule instead of setting it. */
  clear?: boolean;
  reorder_point?: MoneyString;
  reorder_qty?: MoneyString;
  lead_time_days?: number;
  preferred_vendor_party_id?: UuidString | null;
}
export interface InventoryInventoryReservationReleaseInput {
  spec: ReleaseReservationSpec;
}
export interface InventoryInventoryReserveInput {
  spec: ReserveSpec;
}
export interface InventoryInventorySourceDocumentRegisterInput {
  spec: SourceDocumentRegisterSpec;
}
export interface InventoryInventoryTransferCancelInput {
  spec: TransferCancelSpec;
}
export interface InventoryInventoryTransferDispatchInput {
  spec: TransferDispatchSpec;
}
export interface InventoryInventoryTransferReceiveInput {
  spec: TransferReceiveSpec;
}
export interface InventoryInventoryWarehouseCreateInput {
  spec: WarehouseCreateSpec;
}
export interface InventoryInventoryWarehouseDeactivateInput {
  warehouse_id: UuidString;
}
export interface MigrationMigrationActivateInput {
  operation_id: UuidString;
  approval_id: UuidString;
}
export interface MigrationMigrationExpandInput {
  catalog: JsonRecord;
  operation_id: UuidString;
}
export interface MigrationMigrationOpenInput {
  input: NewMigrationOperation;
}
export interface MigrationMigrationResumeInput {
  operation_id: UuidString;
}
export interface MigrationMigrationRollbackInput {
  operation_id: UuidString;
}
export interface MigrationMigrationVerifyInput {
  operation_id: UuidString;
}
export interface PayablesPayablesAllocationApplyInput {
  spec: TypesApplySpec;
}
export interface PayablesPayablesAllocationReverseInput {
  spec: TypesReverseSpec;
}
export interface PayablesPayablesBillCancelInput {
  spec: TypesCancelSpec;
}
export interface PayablesPayablesBillDecideInput {
  spec: TypesDecideSpec;
}
export interface PayablesPayablesBillPostInput {
  spec: TypesPostSpec;
}
export interface PayablesPayablesBillRegisterInput {
  spec: TypesRegisterSpec;
}
export interface PayablesPayablesBillResolveDuplicateInput {
  spec: TypesResolveDuplicateSpec;
}
export interface PayablesPayablesBillSubmitInput {
  spec: TypesSubmitSpec;
}
export interface PayablesPayablesOpenItemCloseInput {
  spec: TypesCloseSpec;
}
export interface PayablesPayablesOpenItemHoldInput {
  spec: HoldSpec;
}
export interface PayablesPayablesOpenItemMaterializeInput {
  spec: TypesMaterializeSpec;
}
export interface PayablesPayablesOpenItemReleaseHoldInput {
  spec: ReleaseHoldSpec;
}
export interface PayablesPayablesOpenItemWriteOffInput {
  spec: TypesWriteOffSpec;
}
export interface SettlementsPaymentsAllocationReverseInput {
  spec: TypesReverseSpec;
}
export interface SettlementsPaymentsApproveInput {
  spec: ApproveSpec;
}
export interface SettlementsPaymentsChargebackRecordInput {
  spec: ChargebackSpec;
}
export interface SettlementsPaymentsPaymentRecordInput {
  spec: RecordSpec;
}
export interface SettlementsPaymentsPrepareInput {
  spec: TypesPrepareSpec;
}
export interface SettlementsPaymentsReceiptRecordInput {
  spec: RecordSpec;
}
export interface SettlementsPaymentsRefundRecordInput {
  spec: RefundSpec;
}
export interface SettlementsPaymentsReleaseInput {
  spec: ReleaseSpec;
}
export interface SettlementsPaymentsUnappliedApplyInput {
  spec: UnappliedApplySpec;
}
export interface ProcurementProcurementBudgetCloseInput {
  spec: BudgetCloseSpec;
}
export interface ProcurementProcurementBudgetCreateInput {
  spec: TypesBudgetCreateSpec;
}
export interface ProcurementProcurementMatchApplyInput {
  spec: MatchApplySpec;
}
export interface ProcurementProcurementMatchDecideInput {
  spec: MatchDecideSpec;
}
export interface ProcurementProcurementMatchPolicySetInput {
  spec: MatchPolicySpec;
}
export interface ProcurementProcurementMatchReceiveInput {
  spec: StockReceiveSpec;
}
export interface ProcurementProcurementPoCancelInput {
  spec: PoCancelSpec;
}
export interface ProcurementProcurementPoCreateInput {
  spec: PoCreateSpec;
}
export interface ProcurementProcurementPoDecideInput {
  spec: PoDecideSpec;
}
export interface ProcurementProcurementPoMarkBilledInput {
  spec: MarkBilledSpec;
}
export interface ProcurementProcurementPoMarkPaidInput {
  spec: MarkPaidSpec;
}
export interface ProcurementProcurementPoRetryCommitInput {
  spec: PoRetryCommitSpec;
}
export interface ProcurementProcurementPoSubmitInput {
  spec: PoSubmitSpec;
}
export interface ProcurementProcurementReceiptDecideToleranceInput {
  spec: ReceiptToleranceDecideSpec;
}
export interface ProcurementProcurementReceiptReceiveInput {
  po_id: UuidString;
  doc_kind: string;
  receipt_ref: string;
  doc_date: string /* YYYY-MM-DD */;
  evidence_id?: UuidString | null;
  lines: ReceiptLineSpec[];
  warehouse_id?: UuidString | null;
  location_id?: UuidString | null;
  book_id: UuidString;
  grni_account_number?: string | null;
  stock_adjustment_account_number?: string | null;
}
export interface ProcurementProcurementReceiptRecordInput {
  spec: ReceiptRecordSpec;
}
export interface ProcurementProcurementRequisitionCancelInput {
  spec: RequisitionCancelSpec;
}
export interface ProcurementProcurementRequisitionConvertInput {
  spec: RequisitionConvertSpec;
}
export interface ProcurementProcurementRequisitionCreateInput {
  spec: RequisitionCreateSpec;
}
export interface ProcurementProcurementRequisitionDecideInput {
  spec: RequisitionDecideSpec;
}
export interface ProcurementProcurementRequisitionRetryReserveInput {
  spec: RequisitionRetrySpec;
}
export interface ProcurementProcurementRequisitionSubmitInput {
  spec: RequisitionSubmitSpec;
}
export interface ProjectsProjectsAllocationRunInput {
  spec: AllocationRunSpec;
}
export interface ProjectsProjectsBudgetCloseInput {
  spec: BudgetTransitionSpec;
}
export interface ProjectsProjectsBudgetCreateInput {
  spec: TypesBudgetCreateSpec;
}
export interface ProjectsProjectsCommitmentCancelInput {
  spec: CommitmentTransitionSpec;
}
export interface ProjectsProjectsCommitmentCommitInput {
  spec: CommitmentTransitionSpec;
}
export interface ProjectsProjectsCommitmentConsumeInput {
  spec: CommitmentConsumeSpec;
}
export interface ProjectsProjectsCommitmentCreateInput {
  spec: CommitmentCreateSpec;
}
export interface ProjectsProjectsCommitmentReleaseInput {
  spec: CommitmentReleaseSpec;
}
export interface ProjectsProjectsCommitmentSubmitInput {
  spec: CommitmentTransitionSpec;
}
export interface ProjectsProjectsCostCreateInput {
  spec: CostEntryCreateSpec;
}
export interface ProjectsProjectsCostTransitionInput {
  spec: CostEntryTransitionSpec;
}
export interface ProjectsProjectsCostCenterCreateInput {
  spec: CostCenterCreateSpec;
}
export interface ProjectsProjectsDriverCreateInput {
  spec: DriverCreateSpec;
}
export interface ProjectsProjectsDriverRetireInput {
  driver_id: UuidString;
  expected_version: number;
}
export interface ProjectsProjectsEntryMarkBilledInput {
  spec: EntryBillingSpec;
}
export interface ProjectsProjectsMilestoneCreateInput {
  spec: MilestoneCreateSpec;
}
export interface ProjectsProjectsMilestoneTransitionInput {
  spec: MilestoneTransitionSpec;
}
export interface ProjectsProjectsPnlInput {
  project_id: UuidString;
  as_of: string /* YYYY-MM-DD */;
}
export interface ProjectsProjectsPnlWorkerInput {
  project_id: UuidString;
}
export interface ProjectsProjectsProjectCreateInput {
  spec: ProjectCreateSpec;
}
export interface ProjectsProjectsProjectTransitionInput {
  spec: ProjectTransitionSpec;
}
export interface ProjectsProjectsRateProfileCreateInput {
  spec: RateProfileCreateSpec;
}
export interface ProjectsProjectsRateProfileRetireInput {
  rate_profile_id: UuidString;
  expected_version: number;
}
export interface ProjectsProjectsRateVersionCreateInput {
  spec: RateVersionCreateSpec;
}
export interface ProjectsProjectsRateVersionTransitionInput {
  spec: RateVersionTransitionSpec;
}
export interface ProjectsProjectsRecurringAddVersionInput {
  spec: TemplateVersionSpec;
}
export interface ProjectsProjectsRecurringCancelInput {
  spec: TemplateCancelSpec;
}
export interface ProjectsProjectsRecurringCreateInput {
  spec: TemplateCreateSpec;
}
export interface ProjectsProjectsRecurringGenerateInput {
  spec: OccurrenceGenerateSpec;
}
export interface ProjectsProjectsRecurringRenewInput {
  spec: TemplateRenewSpec;
}
export interface ProjectsProjectsRecurringRepairInput {
  spec: OccurrenceRepairSpec;
}
export interface ProjectsProjectsRecurringScanInput {
  spec: RecurringScanSpec;
}
export interface ProjectsProjectsRecurringTransitionInput {
  spec: TemplateTransitionSpec;
}
export interface ProjectsProjectsRecurringUsageInput {
  spec: UsageRecordSpec;
}
export interface ProjectsProjectsTimeCreateInput {
  spec: TimeEntryCreateSpec;
}
export interface ProjectsProjectsTimePriceInput {
  spec: TimeEntryPriceSpec;
}
export interface ProjectsProjectsTimeTransitionInput {
  spec: TimeEntryTransitionSpec;
}
export interface ProjectsProjectsWipEvaluateInput {
  spec: WipEvaluateSpec;
}
export interface ProjectsProjectsWipRecognizeInput {
  spec: WipRecognizeSpec;
}
export interface ProjectsProjectsWipRecognizeRequestInput {
  evaluation_id: UuidString;
}
export interface ProjectsProjectsWipPolicyCreateInput {
  spec: WipPolicyCreateSpec;
}
export interface ProjectsProjectsWipPolicyRetireInput {
  policy_id: UuidString;
  expected_version: number;
}
export interface IntegrationsPspConnectionActivateInput {
  spec: TypesActivateSpec;
}
export interface IntegrationsPspConnectionOpenInput {
  spec: OpenConnectionSpec;
}
export interface IntegrationsPspConnectionRequestActivationInput {
  spec: RequestActivationSpec;
}
export interface IntegrationsPspDispatchAttestInput {
  spec: AttestSpec;
}
export interface IntegrationsPspDispatchReconcileInput {
  spec: ReconcileSpec;
}
export interface IntegrationsPspDispatchSubmitInput {
  spec: DocumentDeliveryDispatchSpec;
}
export interface IntegrationsPspSettlementLandInput {
  spec: SettlementLandSpec;
}
export interface IntegrationsPspSettlementPullInput {
  spec: SettlementPullSpec;
}
export interface IntegrationsPspWebhookReceiveInput {
  spec: WebhookSpec;
}
export interface ReceivablesReceivablesAllocationApplyInput {
  spec: TypesApplySpec;
}
export interface ReceivablesReceivablesAllocationReverseInput {
  spec: TypesReverseSpec;
}
export interface ReceivablesReceivablesOpenItemCloseInput {
  spec: TypesCloseSpec;
}
export interface ReceivablesReceivablesOpenItemDisputeInput {
  spec: DisputeSpec;
}
export interface ReceivablesReceivablesOpenItemMaterializeInput {
  spec: TypesMaterializeSpec;
}
export interface ReceivablesReceivablesOpenItemPromiseInput {
  spec: PromiseSpec;
}
export interface ReceivablesReceivablesOpenItemResolveDisputeInput {
  spec: ResolveDisputeSpec;
}
export interface ReceivablesReceivablesOpenItemWriteOffInput {
  spec: TypesWriteOffSpec;
}
export interface ReceivablesReceivablesQuoteConvertInput {
  spec: ConvertQuoteSpec;
}
export interface ReconciliationReconAdjustmentRecordInput {
  spec: TypesAdjustmentSpec;
}
export interface ReconciliationReconCandidatesGenerateInput {
  spec: GenerateSpec;
}
export interface ReconciliationReconLineIgnoreInput {
  spec: IgnoreSpec;
}
export interface ReconciliationReconLineParkInput {
  spec: ParkSpec;
}
export interface ReconciliationReconMatchCommitInput {
  spec: CommitSpec;
}
export interface ReconciliationReconMatchConfirmInput {
  spec: ConfirmSpec;
}
export interface ReconciliationReconMatchRejectInput {
  spec: RejectSpec;
}
export interface ReconciliationReconMatchReverseInput {
  spec: TypesReverseSpec;
}
export interface ReconciliationReconSessionCloseInput {
  spec: TypesCloseSpec;
}
export interface ReconciliationReconSessionOpenInput {
  spec: OpenSessionSpec;
}
export interface RevenueRevenueBillingExecuteInput {
  spec: ExecuteBillingSpec;
}
export interface RevenueRevenueContractActivateInput {
  spec: TypesActivateSpec;
}
export interface RevenueRevenueContractCancelInput {
  spec: TypesCancelSpec;
}
export interface RevenueRevenueContractCompleteInput {
  spec: CompleteSpec;
}
export interface RevenueRevenueContractCreateInput {
  spec: CreateContractSpec;
}
export interface RevenueRevenueContractModifyInput {
  spec: ModifySpec;
}
export interface RevenueRevenueContractPositionInput {
  spec: PositionSpec;
}
export interface RevenueRevenueCreditIssueInput {
  spec: IssueCreditSpec;
}
export interface RevenueRevenueRecognitionExecuteInput {
  spec: ExecuteRecognitionSpec;
}
export interface RevenueRevenueScheduleScanInput {
  spec: ScanSpec;
}
export interface SalesDeliveryLineSpec {
  sales_line_id: UuidString;
  qty: MoneyString;
  location_id?: UuidString | null;
}
export interface SalesDeliveryReturnLineSpec {
  delivery_line_id: UuidString;
  qty: MoneyString;
}
export interface SalesOrderLineSpec {
  catalog_item_id?: UuidString | null;
  description: string;
  uom_code?: string | null;
  ordered_qty: MoneyString;
  unit_price: MoneyString;
  discount_percent?: MoneyString | null;
  tax_code?: string | null;
}
export interface SalesSalesDeliveryRecordInput {
  sales_order_id: UuidString;
  book_id: UuidString;
  delivery_ref?: string | null;
  delivery_date: string /* YYYY-MM-DD */;
  warehouse_id: UuidString;
  release_reservations?: boolean;
  lines: SalesDeliveryLineSpec[];
}
export interface SalesSalesDeliveryReturnInput {
  delivery_id: UuidString;
  book_id: UuidString;
  delivery_ref?: string | null;
  return_date: string /* YYYY-MM-DD */;
  lines: SalesDeliveryReturnLineSpec[];
}
export interface SalesSalesOrderCancelInput {
  sales_order_id: UuidString;
  expected_version?: number | null;
  reason?: string | null;
}
export interface SalesSalesOrderCloseInput {
  sales_order_id: UuidString;
  expected_version?: number | null;
  reason?: string | null;
}
export interface SalesSalesOrderConfirmInput {
  sales_order_id: UuidString;
  expected_version?: number | null;
}
export interface SalesSalesOrderCreateInput {
  book_id?: UuidString | null;
  party_id: UuidString;
  order_ref?: string | null;
  order_date: string /* YYYY-MM-DD */;
  requested_date?: string | null /* YYYY-MM-DD */;
  currency?: string | null;
  warehouse_id?: UuidString | null;
  reserve_stock?: boolean;
  memo?: string | null;
  lines: SalesOrderLineSpec[];
}
export interface SalesSalesOrderInvoiceInput {
  sales_order_id: UuidString;
  series_id?: UuidString | null;
  payment_terms_id?: UuidString | null;
  due_date?: string | null /* YYYY-MM-DD */;
  memo?: string | null;
}
export interface SalesSalesOrderUpdateInput {
  sales_order_id: UuidString;
  expected_version: number;
  party_id: UuidString;
  order_ref?: string | null;
  order_date: string /* YYYY-MM-DD */;
  requested_date?: string | null /* YYYY-MM-DD */;
  warehouse_id?: UuidString | null;
  reserve_stock?: boolean;
  memo?: string | null;
  lines: SalesOrderLineSpec[];
}
export interface SimulationSimulationScenarioApplyInput {
  spec: TypesApplySpec;
}
export interface SimulationSimulationScenarioOpenInput {
  spec: OpenSpec;
}
export interface SimulationSimulationScenarioPostInput {
  spec: TypesPostSpec;
}
export interface SimulationSimulationScenarioRunInput {
  spec: RunSpec;
}
export interface TemporalTemporalSnapshotCaptureInput {
  spec: CaptureSpec;
}
export interface TreasuryTreasuryAssumptionsRegisterInput {
  spec: AssumptionSpec;
}
export interface TreasuryTreasuryAssumptionsWithdrawInput {
  spec: WithdrawSpec;
}
export interface TreasuryTreasuryCashAccountsDeclareInput {
  spec: CashAccountSpec;
}
export interface TreasuryTreasuryForecastRunInput {
  spec: ForecastSpec;
}
export interface TreasuryTreasuryScenarioEvaluateInput {
  spec: ScenarioSpec;
}
export interface TreasuryTreasurySuggestionsApplyInput {
  spec: TypesApplySpec;
}
export interface TreasuryTreasurySuggestionsProposeInput {
  spec: SuggestionSpec;
}
export interface WorkflowWorkflowApprovalDecideInput {
  approval_id: UuidString;
  decision: "approve" | "reject";
  reason: string | null;
}
export interface WorkflowWorkflowApprovalRequestInput {
  input: NewApproval;
}
export interface WorkflowWorkflowApprovalRevokeInput {
  approval_id: UuidString;
  reason: string | null;
}
export interface WorkflowWorkflowApprovalsExpireOverdueInput {
  // no payload fields
}
export interface WorkflowWorkflowDeadLetterResolveInput {
  dead_letter_id: UuidString;
  resolution: string;
}
export interface WorkflowWorkflowExecuteInput {
  input: ExecuteInput;
}
export interface WorkflowWorkflowPolicyActivateInput {
  name: string;
  revision: number;
}
export interface WorkflowWorkflowPolicyEvaluateInput {
  set_name: string;
  input: TypesPolicyInput;
}
export interface WorkflowWorkflowPolicyUpsertSetInput {
  input: NewPolicySet;
}
export interface WorkflowWorkflowPreviewCreateInput {
  input: NewPreview;
}
export interface WorkflowWorkflowPreviewsExpireOverdueInput {
  // no payload fields
}
export interface WorkflowWorkflowWorkitemClaimInput {
  work_item_id: UuidString;
  worker: string;
  lease_ms: number;
}
export interface WorkflowWorkflowWorkitemClaimNextInput {
  queue: string;
  worker: string;
  lease_ms: number;
  limit: number;
}
export interface WorkflowWorkflowWorkitemCreateInput {
  input: NewWorkItem;
}
export interface WorkflowWorkflowWorkitemTransitionInput {
  work_item_id: UuidString;
  spec: TransitionSpec;
}
export interface WorkflowWorkflowWorkitemsSyncDeadLettersInput {
  limit: number;
}
export interface ConsolidationGetGroupParams {
  cons_group_id?: UuidString;
}
export interface ConsolidationGetRunParams {
  run_id?: UuidString;
}
export interface ConsolidationListRunsParams {
  cons_group_id?: UuidString;
}
export interface ControlsListFindingsParams {
  query?: FindingQuery;
}
export interface ControlsGetFindingParams {
  finding_id?: UuidString;
}
export interface ControlsListEvaluationsParams {
  control_key?: string | null;
  limit?: number;
}
export interface ControlsListDefinitionsParams {
  // no query fields
}
export interface CopilotGetAutomationParams {
  automation_id?: UuidString;
}
export interface CopilotListAutomationsParams {
  state?: "needs_review" | "disabled" | "active" | "suspended" | "exhausted" | "cancelled" | null;
  limit?: number;
}
export interface CopilotListMyMemoryNotesParams {
  limit?: number;
}
export interface CopilotGetEvalDatasetParams {
  dataset_id?: UuidString;
}
export interface CopilotGetEvalRunParams {
  run_id?: UuidString;
}
export interface CopilotAutomationJobsParams {
  automation_id?: UuidString;
}
export interface CopilotPreviewRecordParams {
  tool?: string;
  payable?: boolean;
  args?: JsonValue;
}
export interface CopilotPreviewConfirmMatchParams {
  tool?: string;
  args?: JsonValue;
}
export interface CopilotPreviewCorrectDocumentParams {
  tool?: string;
  args?: JsonValue;
}
export interface CopilotStatementParams {
  tool?: string;
  receivable?: boolean;
  args?: JsonValue;
  max_items?: number;
}
export interface EvidenceGetObjectParams {
  evidence_id?: UuidString;
}
export interface EvidenceListObjectsParams {
  document_type?: string | null;
  cursor?: string | null;
  limit?: number;
}
export interface EvidenceListVersionsParams {
  evidence_id?: UuidString;
  cursor?: string | null;
  limit?: number;
}
export interface EvidenceListExtractionRunsParams {
  evidence_id?: UuidString;
  cursor?: string | null;
  limit?: number;
}
export interface EvidenceGetExtractionRunParams {
  run_id?: UuidString;
}
export type EvidenceInboundEmailParams = Record<string, never>;
export interface ExtensionsListPacksParams {
  // no query fields
}
export interface ExtensionsGetPackParams {
  pack_id?: string;
  pack_version?: string;
}
export interface ExtensionsListCapabilitiesParams {
  env?: "sandbox" | "production";
}
export interface ExtensionsListActivationsParams {
  pack_id?: string;
  pack_version?: string;
}
export interface FxGetRateVersionParams {
  rate_version_id?: UuidString;
}
export interface FxGetRevaluationParams {
  revaluation_id?: UuidString;
}
export interface IntercompanyGetOperationParams {
  correlation_id?: string;
}
export interface IntercompanyListOperationsParams {
  // no query fields
}
export interface InventoryGetItemParams {
  item_id?: UuidString;
}
export interface InventoryGetBalanceParams {
  item_id?: UuidString;
  warehouse_id?: UuidString;
  location_id?: UuidString;
}
export interface InventoryListBalancesParams {
  item_id?: UuidString | null;
  warehouse_id?: UuidString | null;
  limit?: number;
}
export interface InventoryGetMovementParams {
  movement_id?: UuidString;
}
export interface InventoryListMovementsParams {
  item_id?: UuidString;
  warehouse_id?: UuidString | null;
  limit?: number;
}
export interface InventoryGetReservationParams {
  reservation_id?: UuidString;
}
export interface InventoryListReservationsParams {
  item_id?: UuidString | null;
  warehouse_id?: UuidString | null;
  state?: "active" | "released" | "consumed" | null;
  limit?: number;
}
export interface InventoryGetTransferParams {
  transfer_id?: UuidString;
}
export interface InventoryListTransfersParams {
  item_id?: UuidString | null;
  state?: "in_transit" | "completed" | "cancelled" | null;
  limit?: number;
}
export interface InventoryGetCostingPolicyParams {
  book_id?: UuidString;
}
export interface PayablesGetBillParams {
  bill_id?: UuidString;
}
export interface PayablesListBillsParams {
  filter?: BillFilter;
}
export interface PayablesGetOpenItemParams {
  open_item_id?: UuidString;
}
export interface PayablesGetOpenItemByHeaderParams {
  origin_header_id?: UuidString;
}
export interface PayablesListOpenItemsParams {
  filter?: RowsOpenItemFilter;
}
export interface PayablesGetSettlementParams {
  settlement_id?: UuidString;
}
export interface PayablesVendorStatementParams {
  party_id?: UuidString;
}
export interface ProcurementGetMatchParams {
  match_id?: UuidString;
}
export interface ProcurementMatchTieOutParams {
  book_id?: UuidString;
  grni_account_number?: string;
}
export interface ProcurementGetRequisitionParams {
  requisition_id?: UuidString;
}
export interface ProcurementGetPoParams {
  po_id?: UuidString;
}
export interface ProcurementGetReceiptParams {
  receipt_id?: UuidString;
}
export interface ProcurementListPoReceiptsParams {
  po_id?: UuidString;
}
export interface ProcurementGetBudgetParams {
  budget_id?: UuidString;
}
export interface ReceivablesGetOpenItemParams {
  open_item_id?: UuidString;
}
export interface ReceivablesGetOpenItemByHeaderParams {
  origin_header_id?: UuidString;
}
export interface ReceivablesListOpenItemsParams {
  filter?: RowsOpenItemFilter;
}
export interface ReceivablesGetSettlementParams {
  settlement_id?: UuidString;
}
export interface ReportingArAgingParams {
  spec?: AgingSpec;
}
export interface ReportingApAgingParams {
  spec?: AgingSpec;
}
export interface ReportingCustomerStatementParams {
  spec?: StatementSpec;
}
export interface ReportingVendorStatementParams {
  spec?: StatementSpec;
}
export interface ReportingControlTieOutParams {
  spec?: TieOutSpec;
}
export interface ReportingMoneySnapshotParams {
  spec?: MoneySnapshotSpec;
}
export interface SettlementsGetPaymentParams {
  payment_id?: UuidString;
}
export interface SettlementsGetIntentParams {
  intent_id?: UuidString;
}
export interface SimulationGetScenarioParams {
  scenario_id?: UuidString;
}
export interface SimulationListScenariosParams {
  limit?: number | null;
}
export interface SimulationListBatchesParams {
  scenario_id?: UuidString;
}
export interface SimulationListRunsParams {
  scenario_id?: UuidString;
  limit?: number | null;
}
export interface SimulationGetDiffReportParams {
  scenario_id?: UuidString;
  run_id?: UuidString;
}
export interface SimulationListProposalsParams {
  scenario_id?: UuidString;
  limit?: number | null;
}
export interface TemporalGetManifestParams {
  manifest_id?: UuidString;
}
export interface TemporalListManifestsParams {
  report_kind?: JsonRecord | null;
  limit?: number | null;
}
export interface TemporalAccountActivityParams {
  spec?: ActivitySpec;
}
export interface TemporalJournalLinesParams {
  spec?: LinesSpec;
}
export interface TemporalLineageDrilldownParams {
  spec?: LineageSpec;
}
export interface TemporalCoverageReportParams {
  spec?: CoverageSpec;
}
export interface TreasuryCashPositionsParams {
  entity_id?: UuidString;
  book_id?: UuidString;
}
export interface TreasuryGetForecastParams {
  forecast_run_id?: UuidString;
}
export interface TreasuryListForecastRunsParams {
  limit?: number;
}
export interface TreasuryListScenarioEvaluationsParams {
  limit?: number;
}
export interface TreasuryListSuggestionsParams {
  status?: JsonRecord | null;
  limit?: number;
}
export interface TreasuryListCashAccountsParams {
  // no query fields
}
export interface TreasuryListAssumptionsParams {
  // no query fields
}
export interface WorkflowGetApprovalParams {
  approval_id?: UuidString;
}
export interface WorkflowListApprovalsParams {
  state?: "requested" | "approved" | "rejected" | "expired" | "revoked" | null;
  limit?: number;
}
export interface WorkflowListApprovalStepsParams {
  approval_id?: UuidString;
}
export interface WorkflowGetWorkItemParams {
  work_item_id?: UuidString;
}
export interface WorkflowListWorkItemsParams {
  queue?: string | null;
  status?: "open" | "in_progress" | "blocked" | "snoozed" | "resolved" | "dismissed" | "superseded" | null;
  limit?: number;
}
export interface WorkflowGetPreviewParams {
  preview_id?: UuidString;
}
export interface WorkflowListPreviewsParams {
  status?: "valid" | "executed" | "stale" | "expired" | null;
  limit?: number;
}
export interface WorkflowGetPolicySetParams {
  name?: string;
  revision?: number;
}
export interface WorkflowListPolicyDecisionsParams {
  limit?: number;
}
export interface WorkflowListPolicyRulesParams {
  policy_set_id?: UuidString;
}
export interface AssetsGetVersionParams {
  schedule_version_id?: UuidString;
}
export interface AssetsCurrentVersionParams {
  schedule_id?: UuidString;
}
export interface AssetsGetProfileParams {
  profile_id?: UuidString;
}
export interface BankingGetImportParams {
  import_id?: UuidString;
}
export interface BooksGetMapParams {
  map_id?: UuidString;
}
export interface BooksActiveMapForParams {
  entity_id?: UuidString;
  source_kind?: string;
}
export interface CloseGetDefinitionParams {
  definition_id?: UuidString;
}
export interface CloseGetDefinitionByCodeParams {
  entity_id?: UuidString;
  book_id?: UuidString;
  code?: string;
}
export interface CloseListDefinitionsParams {
  entity_id?: UuidString;
  book_id?: UuidString;
}
export interface CloseListChecksParams {
  definition_id?: UuidString;
  definition_version?: number;
}
export interface CloseGetRunParams {
  run_id?: UuidString;
}
export interface CloseSnapshotsForRunParams {
  run_id?: UuidString;
}
export interface CloseGetEpochParams {
  book_id?: UuidString;
  period_id?: UuidString;
}
export interface CommandsListAuditForCommandParams {
  command_id?: UuidString;
}
export interface CommandsListEffectsParams {
  command_id?: UuidString;
}
export interface CommandsReadReceiptParams {
  operation?: string;
  idempotency_key?: string;
}
export interface CommandsGetReceiptParams {
  command_id?: UuidString;
}
export interface CommercialLoadJournalMirrorParams {
  journal_id?: UuidString;
}
export interface CommercialGetSeriesParams {
  entity_id?: UuidString;
  series_id?: UuidString;
}
export interface CommercialGetHeaderParams {
  entity_id?: UuidString;
  header_id?: UuidString;
}
export interface CommercialListLinesParams {
  header_id?: UuidString;
}
export interface CommercialLoadTaxCodeParams {
  code?: string;
}
export interface CommercialGetByKeyParams {
  book_id?: UuidString;
  account_role?: "ar_control" | "ap_control" | "customer_advance" | "vendor_advance" | "revenue_default" | "expense_default" | "tax_payable" | "tax_receivable" | "bank_fees" | "suspense";
  currency?: JsonRecord | null;
}
export interface CommercialGetByLabelParams {
  party_id?: UuidString;
  label?: string;
}
export interface CommercialCurrentRevisionParams {
  beneficiary_id?: UuidString;
}
export interface CommercialGetItemParams {
  entity_id?: UuidString;
  sku?: string;
}
export interface CommercialGetItemByIdParams {
  catalog_item_id?: UuidString;
}
export interface CommercialGetUomParams {
  entity_id?: UuidString;
  uom_code?: string;
}
export interface CommercialGetPriceParams {
  price_id?: UuidString;
}
export interface CommercialGetByExternalRefParams {
  entity_id?: UuidString;
  external_ref?: string;
}
export interface ConsolidationListMembersParams {
  cons_group_id?: UuidString;
}
export interface ConsolidationGetMemberParams {
  member_id?: UuidString;
}
export interface ConsolidationListMappingsParams {
  cons_group_id?: UuidString;
}
export interface ConsolidationListRulesParams {
  cons_group_id?: UuidString;
}
export interface ConsolidationGetRuleParams {
  rule_id?: UuidString;
}
export interface ConsolidationListRunSourcesParams {
  run_id?: UuidString;
}
export interface ConsolidationDrilldownLinesParams {
  cons_group_id?: UuidString;
  run_id?: UuidString;
  group_account_number?: JsonRecord | null;
}
export interface ConsolidationListRunEliminationsParams {
  run_id?: UuidString;
}
export interface ConsolidationReadSourceParams {
  member?: ConsMember;
  cutoff?: string /* YYYY-MM-DD */;
}
export interface ConsolidationCurrentHeadParams {
  book_id?: UuidString;
}
export interface ContextGetBookParams {
  id?: UuidString;
}
export interface ContextGetBookByCodeParams {
  entity_id?: UuidString;
  code?: string;
}
export interface ContextActivePrimaryBookParams {
  entity_id?: UuidString;
}
export interface ContextGetFiscalPeriodParams {
  id?: UuidString;
}
export interface ContextGetEntityProfileParams {
  entity_id?: UuidString;
}
export interface EvidenceFetchInScopeParams {
  run_id?: UuidString;
}
export interface EvidenceListForObjectParams {
  evidence_id?: UuidString;
  cursor?: JsonRecord | null;
  limit?: number;
}
export interface ExpensesGetClaimParams {
  entity_id?: UuidString;
  claim_id?: UuidString;
}
export interface ExpensesListLinesParams {
  claim_id?: UuidString;
}
export interface ExpensesListReceiptsParams {
  claim_id?: UuidString;
}
export interface ExpensesGetProfileParams {
  entity_id?: UuidString;
  profile_id?: UuidString;
}
export interface ExpensesActiveProfileParams {
  entity_id?: UuidString;
}
export interface ExpensesListRatesParams {
  profile_id?: UuidString;
}
export interface ExpensesGetClearingParams {
  entity_id?: UuidString;
  clearing_id?: UuidString;
}
export interface FxGetVersionByNaturalParams {
  entity_id?: UuidString;
  source?: string;
  source_name?: string;
  version_label?: string;
}
export interface FxGetVersionParams {
  rate_version_id?: UuidString;
}
export interface FxGetRateInVersionParams {
  rate_version_id?: UuidString;
  base?: string;
  quote?: string;
}
export interface FxListRatesInVersionParams {
  rate_version_id?: UuidString;
}
export interface FxListConversionsForSubjectParams {
  subject_kind?: string;
  subject_id?: UuidString;
}
export interface FxGetSettleConversionParams {
  allocation_id?: UuidString;
}
export interface FxGetParkConversionParams {
  settlement_id?: UuidString;
}
export interface FxGetRunParams {
  revaluation_id?: UuidString;
}
export interface FxListRunLinesParams {
  revaluation_id?: UuidString;
}
export interface FxListArItemsForRevalParams {
  entity_id?: UuidString;
  book_id?: UuidString;
  functional?: string;
}
export interface FxListApItemsForRevalParams {
  entity_id?: UuidString;
  book_id?: UuidString;
  functional?: string;
}
export interface FxGetStoredRateParams {
  rate_id?: UuidString;
}
export interface IntegrationsLoadVerifiedSnapshotParams {
  entity_id?: UuidString;
  header_id?: UuidString;
}
export interface IntegrationsGetSnapshotParams {
  entity_id?: UuidString;
  header_id?: UuidString;
}
export interface IntegrationsGetArtifactParams {
  entity_id?: UuidString;
  artifact_id?: UuidString;
}
export interface IntegrationsGetArtifactByIdentityParams {
  entity_id?: UuidString;
  render_template?: string;
  template_version?: number;
  locale?: string;
  content_hash?: string;
}
export interface IntegrationsGetIntentParams {
  entity_id?: UuidString;
  intent_id?: UuidString;
}
export interface IntegrationsGetIntentByDedupeParams {
  entity_id?: UuidString;
  dedupe_key?: string;
}
export interface IntegrationsListAttemptsParams {
  entity_id?: UuidString;
  intent_id?: UuidString;
}
export interface IntegrationsGetConnectionByKeyParams {
  entity_id?: UuidString;
  provider?: string;
  connection_key?: string;
}
export interface IntegrationsGetDispatchByIntentParams {
  entity_id?: UuidString;
  intent_id?: UuidString;
}
export interface IntegrationsGetDispatchByProviderRefParams {
  entity_id?: UuidString;
  connection_id?: UuidString;
  provider_ref?: string;
}
export interface IntegrationsGetReportParams {
  entity_id?: UuidString;
  connection_id?: UuidString;
  provider_report_id?: string;
}
export interface IntegrationsGetLineByRefParams {
  entity_id?: UuidString;
  connection_id?: UuidString;
  provider_ref?: string;
}
export interface InventoryGetWarehouseParams {
  entity_id?: UuidString;
  warehouse_id?: UuidString;
}
export interface InventoryGetLocationParams {
  entity_id?: UuidString;
  location_id?: UuidString;
}
export interface InventoryActiveCostingPolicyParams {
  entity_id?: UuidString;
  book_id?: UuidString;
}
export interface InventoryGetSourceDocumentParams {
  entity_id?: UuidString;
  source_document_id?: UuidString;
}
export interface InventoryGetSourceLineParams {
  entity_id?: UuidString;
  source_line_id?: UuidString;
}
export interface InventoryListSourceLinesParams {
  entity_id?: UuidString;
  source_document_id?: UuidString;
}
export interface JobsListOpenParams {
  limit?: number;
}
export interface JobsReportAmbiguousParams {
  effect_id?: UuidString;
  lease?: Lease;
  evidence?: JsonValue | null;
}
export interface PayablesGetBillByRefParams {
  entity_id?: UuidString;
  party_id?: UuidString;
  vendor_ref_norm?: string;
}
export interface PayablesGetBillByHeaderParams {
  entity_id?: UuidString;
  header_id?: UuidString;
}
export interface PayablesListBillsByRefParams {
  entity_id?: UuidString;
  party_id?: UuidString;
  vendor_ref_norm?: string;
}
export interface PayablesListDuplicateCandidatesParams {
  entity_id?: UuidString;
  party_id?: UuidString;
  currency?: string;
  declared_total?: MoneyString;
  vendor_invoice_date?: string /* YYYY-MM-DD */;
  window_days?: number;
  exclude_header_id?: UuidString;
}
export interface PayablesListBillEventsParams {
  bill_id?: UuidString;
}
export interface PayablesGetAllocationParams {
  entity_id?: UuidString;
  allocation_id?: UuidString;
}
export interface PayablesGetReversalOfParams {
  allocation_id?: UuidString;
}
export interface PayablesListAllocationsForItemParams {
  open_item_id?: UuidString;
}
export interface PayablesListAllocationsForSettlementParams {
  settlement_id?: UuidString;
}
export interface PayablesListItemEventsParams {
  open_item_id?: UuidString;
}
export interface PayablesGetScheduleParams {
  header_id?: UuidString;
}
export interface PayablesListSettlementsForPartyParams {
  entity_id?: UuidString;
  party_id?: UuidString;
}
export interface PostingGetJournalParams {
  id?: UuidString;
}
export interface PostingJournalLinesParams {
  journal_id?: UuidString;
}
export interface ProcurementTieOutParams {
  entity_id?: UuidString;
  book_id?: UuidString;
  grni_account_number?: string;
}
export interface ProjectsGetCostCenterParams {
  entity_id?: UuidString;
  cost_center_id?: UuidString;
}
export interface ProjectsGetCostCenterByCodeParams {
  entity_id?: UuidString;
  code?: string;
}
export interface ProjectsGetProjectParams {
  entity_id?: UuidString;
  project_id?: UuidString;
}
export interface ProjectsGetBudgetParams {
  entity_id?: UuidString;
  budget_id?: UuidString;
}
export interface ProjectsGetBudgetEventByDedupeParams {
  entity_id?: UuidString;
  budget_id?: UuidString;
  dedupe_key?: string;
}
export interface ProjectsGetCommitmentParams {
  entity_id?: UuidString;
  commitment_id?: UuidString;
}
export interface ProjectsGetTimeEntryParams {
  entity_id?: UuidString;
  time_entry_id?: UuidString;
}
export interface ProjectsGetCostEntryByDedupeParams {
  entity_id?: UuidString;
  project_id?: UuidString;
  dedupe_key?: string;
}
export interface ProjectsGetCostEntryParams {
  entity_id?: UuidString;
  cost_entry_id?: UuidString;
}
export interface ProjectsGetRateProfileParams {
  entity_id?: UuidString;
  rate_profile_id?: UuidString;
}
export interface ProjectsGetRateVersionParams {
  entity_id?: UuidString;
  rate_version_id?: UuidString;
}
export interface ProjectsGetMilestoneParams {
  entity_id?: UuidString;
  milestone_id?: UuidString;
}
export interface ProjectsGetTemplateParams {
  entity_id?: UuidString;
  template_id?: UuidString;
}
export interface ProjectsGetOccurrenceParams {
  entity_id?: UuidString;
  occurrence_id?: UuidString;
}
export interface ProjectsGetOccurrenceByKeyParams {
  entity_id?: UuidString;
  template_id?: UuidString;
  occurrence_key?: string;
}
export interface ProjectsGetWipPolicyParams {
  entity_id?: UuidString;
  policy_id?: UuidString;
}
export interface ProjectsGetWipEvaluationParams {
  entity_id?: UuidString;
  evaluation_id?: UuidString;
}
export interface ProjectsGetWipEvaluationAtParams {
  entity_id?: UuidString;
  project_id?: UuidString;
  kind?: "not" | "never";
  as_of?: string /* YYYY-MM-DD */;
}
export interface ProjectsGetDriverParams {
  entity_id?: UuidString;
  driver_id?: UuidString;
}
export interface ProjectsGetAllocationParams {
  entity_id?: UuidString;
  allocation_id?: UuidString;
}
export interface ReceivablesGetSettlementByRefParams {
  entity_id?: UuidString;
  kind?: "write_off" | "void_absorb";
  source_ref?: string;
}
export interface ReceivablesGetAllocationParams {
  entity_id?: UuidString;
  allocation_id?: UuidString;
}
export interface ReceivablesGetReversalOfParams {
  allocation_id?: UuidString;
}
export interface ReceivablesListAllocationsForItemParams {
  open_item_id?: UuidString;
}
export interface ReceivablesListAllocationsForSettlementParams {
  settlement_id?: UuidString;
}
export interface ReceivablesListItemEventsParams {
  open_item_id?: UuidString;
}
export interface ReceivablesGetConversionByQuoteParams {
  entity_id?: UuidString;
  quote_header_id?: UuidString;
}
export interface ReceivablesGetScheduleParams {
  header_id?: UuidString;
}
export interface ReconciliationFetchSessionParams {
  session_id?: UuidString;
}
export interface ReconciliationFetchSessionLineParams {
  session_id?: UuidString;
  bank_line_id?: UuidString;
}
export interface ReconciliationFetchSessionLinesParams {
  session_id?: UuidString;
}
export interface ReconciliationFetchBankLineParams {
  entity_id?: UuidString;
  bank_line_id?: UuidString;
  for_update?: boolean;
}
export interface ReconciliationFetchMatchParams {
  match_id?: UuidString;
}
export interface ReconciliationMatchLeftLinesParams {
  match_id?: UuidString;
}
export interface ReconciliationFetchAdjustmentParams {
  adjustment_id?: UuidString;
}
export interface ReconciliationFetchAdjustmentByKeyParams {
  entity_id?: UuidString;
  bank_line_id?: UuidString;
  classification?: string;
}
export interface ReconciliationMatchEventsParams {
  match_id?: UuidString;
}
export interface RevenueGetContractParams {
  contract_id?: UuidString;
}
export interface RevenueCurrentVersionParams {
  contract_id?: UuidString;
}
export interface RevenueGetVersionParams {
  contract_version_id?: UuidString;
}
export interface SettlementsGetPaymentBySettlementParams {
  settlement_id?: UuidString;
}
export interface SettlementsGetSourceEventParams {
  entity_id?: UuidString;
  provider?: string;
  source_event_id?: string;
}
export interface TreasuryGetAssumptionParams {
  entity_id?: UuidString;
  assumption_id?: UuidString;
}
export interface TreasuryGetForecastRunParams {
  entity_id?: UuidString;
  run_id?: UuidString;
}
export interface TreasuryListForecastLinesParams {
  run_id?: UuidString;
}
export interface WorkflowActiveSetParams {
  entity_id?: UuidString;
  name?: string;
}
export interface WorkflowGetSetParams {
  entity_id?: UuidString;
  name?: string;
  revision?: number;
}
export interface WorkflowGetDecisionParams {
  decision_id?: UuidString;
}
export interface WorkflowListDecisionsParams {
  entity_id?: UuidString;
  limit?: number;
}
export const financeV2 = {
  commands: {
    /** POST /api/v2/finance/commands/agent.automation.activate */
    copilotAgentAutomationActivate: (input: CopilotAgentAutomationActivateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/agent.automation.activate",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/agent.automation.cancel */
    copilotAgentAutomationCancel: (input: CopilotAgentAutomationCancelInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/agent.automation.cancel",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/agent.automation.disable */
    copilotAgentAutomationDisable: (input: CopilotAgentAutomationDisableInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/agent.automation.disable",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/agent.automation.import */
    copilotAgentAutomationImport: (input: CopilotAgentAutomationImportInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/agent.automation.import",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/agent.automation.register */
    copilotAgentAutomationRegister: (input: CopilotAgentAutomationRegisterInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/agent.automation.register",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/agent.automation.suspend */
    copilotAgentAutomationSuspend: (input: CopilotAgentAutomationSuspendInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/agent.automation.suspend",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/agent.eval.dataset.register */
    copilotAgentEvalDatasetRegister: (input: CopilotAgentEvalDatasetRegisterInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/agent.eval.dataset.register",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/agent.eval.run.queue */
    copilotAgentEvalRunQueue: (input: CopilotAgentEvalRunQueueInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/agent.eval.run.queue",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/agent.memory.forget */
    copilotAgentMemoryForget: (input: CopilotAgentMemoryForgetInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/agent.memory.forget",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/agent.memory.record */
    copilotAgentMemoryRecord: (input: CopilotAgentMemoryRecordInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/agent.memory.record",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/assets.asset.capitalize */
    assetsAssetsAssetCapitalize: (input: AssetsAssetsAssetCapitalizeInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/assets.asset.capitalize",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/assets.asset.dispose */
    assetsAssetsAssetDispose: (input: AssetsAssetsAssetDisposeInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/assets.asset.dispose",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/assets.asset.impair */
    assetsAssetsAssetImpair: (input: AssetsAssetsAssetImpairInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/assets.asset.impair",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/assets.asset.register */
    assetsAssetsAssetRegister: (input: AssetsAssetsAssetRegisterInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/assets.asset.register",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/assets.deferral.register */
    assetsAssetsDeferralRegister: (input: AssetsAssetsDeferralRegisterInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/assets.deferral.register",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/assets.deferral.settle */
    assetsAssetsDeferralSettle: (input: AssetsAssetsDeferralSettleInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/assets.deferral.settle",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/assets.lease.activate */
    assetsAssetsLeaseActivate: (input: AssetsAssetsLeaseActivateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/assets.lease.activate",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/assets.lease.profile.create */
    assetsAssetsLeaseProfileCreate: (input: AssetsAssetsLeaseProfileCreateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/assets.lease.profile.create",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/assets.lease.profile.enable */
    assetsAssetsLeaseProfileEnable: (input: AssetsAssetsLeaseProfileEnableInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/assets.lease.profile.enable",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/assets.lease.register */
    assetsAssetsLeaseRegister: (input: AssetsAssetsLeaseRegisterInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/assets.lease.register",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/assets.occurrence.post */
    assetsAssetsOccurrencePost: (input: AssetsAssetsOccurrencePostInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/assets.occurrence.post",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/assets.occurrence.post_due */
    assetsAssetsOccurrencePostDue: (input: AssetsAssetsOccurrencePostDueInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/assets.occurrence.post_due",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/assets.schedule.revise */
    assetsAssetsScheduleRevise: (input: AssetsAssetsScheduleReviseInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/assets.schedule.revise",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/banking.account.open */
    bankingBankingAccountOpen: (input: BankingBankingAccountOpenInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/banking.account.open",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/banking.account.update */
    bankingBankingAccountUpdate: (input: BankingBankingAccountUpdateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/banking.account.update",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/banking.import.commit */
    bankingBankingImportCommit: (input: BankingBankingImportCommitInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/banking.import.commit",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/banking.import.parse */
    bankingBankingImportParse: (input: BankingBankingImportParseInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/banking.import.parse",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/banking.import.stage */
    bankingBankingImportStage: (input: BankingBankingImportStageInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/banking.import.stage",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/books.adjustment.post */
    booksBooksAdjustmentPost: (input: BooksBooksAdjustmentPostInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/books.adjustment.post",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/books.batch.post */
    booksBooksBatchPost: (input: BooksBooksBatchPostInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/books.batch.post",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/books.initialize */
    booksBooksInitialize: (input: BooksBooksInitializeInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/books.initialize",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/books.map.activate */
    booksBooksMapActivate: (input: BooksBooksMapActivateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/books.map.activate",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/books.map.create */
    booksBooksMapCreate: (input: BooksBooksMapCreateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/books.map.create",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/books.secondary.create */
    booksBooksSecondaryCreate: (input: BooksBooksSecondaryCreateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/books.secondary.create",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/close.definition.activate */
    closeCloseDefinitionActivate: (input: CloseCloseDefinitionActivateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/close.definition.activate",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/close.definition.create */
    closeCloseDefinitionCreate: (input: CloseCloseDefinitionCreateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/close.definition.create",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/close.definition.retire */
    closeCloseDefinitionRetire: (input: CloseCloseDefinitionRetireInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/close.definition.retire",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/close.definition.revise */
    closeCloseDefinitionRevise: (input: CloseCloseDefinitionReviseInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/close.definition.revise",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/close.evidence.attach */
    closeCloseEvidenceAttach: (input: CloseCloseEvidenceAttachInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/close.evidence.attach",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/close.period.commit */
    closeClosePeriodCommit: (input: CloseClosePeriodCommitInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/close.period.commit",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/close.period.reopen */
    closeClosePeriodReopen: (input: CloseClosePeriodReopenInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/close.period.reopen",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/close.readiness.evaluate */
    closeCloseReadinessEvaluate: (input: CloseCloseReadinessEvaluateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/close.readiness.evaluate",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/close.run.open */
    closeCloseRunOpen: (input: CloseCloseRunOpenInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/close.run.open",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/close.signoff.record */
    closeCloseSignoffRecord: (input: CloseCloseSignoffRecordInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/close.signoff.record",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/commercial.account_role.map */
    commercialCommercialAccountRoleMap: (input: CommercialCommercialAccountRoleMapInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/commercial.account_role.map",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/commercial.beneficiary.register */
    commercialCommercialBeneficiaryRegister: (input: CommercialCommercialBeneficiaryRegisterInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/commercial.beneficiary.register",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/commercial.beneficiary.revise */
    commercialCommercialBeneficiaryRevise: (input: CommercialCommercialBeneficiaryReviseInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/commercial.beneficiary.revise",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/commercial.catalog.upsert */
    commercialCommercialCatalogUpsert: (input: CommercialCommercialCatalogUpsertInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/commercial.catalog.upsert",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/commercial.contact.map */
    commercialCommercialContactMap: (input: CommercialCommercialContactMapInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/commercial.contact.map",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/commercial.contacts.import */
    commercialCommercialContactsImport: (input: CommercialCommercialContactsImportInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/commercial.contacts.import",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/commercial.document.cancel_replace */
    commercialCommercialDocumentCancelReplace: (input: CommercialCommercialDocumentCancelReplaceInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/commercial.document.cancel_replace",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/commercial.document.correct */
    commercialCommercialDocumentCorrect: (input: CommercialCommercialDocumentCorrectInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/commercial.document.correct",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/commercial.document.discard */
    commercialCommercialDocumentDiscard: (input: CommercialCommercialDocumentDiscardInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/commercial.document.discard",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/commercial.document.draft */
    commercialCommercialDocumentDraft: (input: CommercialCommercialDocumentDraftInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/commercial.document.draft",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/commercial.document.fulfill */
    commercialCommercialDocumentFulfill: (input: CommercialCommercialDocumentFulfillInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/commercial.document.fulfill",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/commercial.document.issue */
    commercialCommercialDocumentIssue: (input: CommercialCommercialDocumentIssueInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/commercial.document.issue",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/commercial.document.update */
    commercialCommercialDocumentUpdate: (input: CommercialCommercialDocumentUpdateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/commercial.document.update",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/commercial.document.void */
    commercialCommercialDocumentVoid: (input: CommercialCommercialDocumentVoidInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/commercial.document.void",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/commercial.document_series.upsert */
    commercialCommercialDocumentSeriesUpsert: (input: CommercialCommercialDocumentSeriesUpsertInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/commercial.document_series.upsert",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/commercial.party.create */
    commercialCommercialPartyCreate: (input: CommercialCommercialPartyCreateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/commercial.party.create",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/commercial.party.update */
    commercialCommercialPartyUpdate: (input: CommercialCommercialPartyUpdateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/commercial.party.update",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/commercial.terms.upsert */
    commercialCommercialTermsUpsert: (input: CommercialCommercialTermsUpsertInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/commercial.terms.upsert",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/consolidation.elimination_rule.create */
    consolidationConsolidationEliminationRuleCreate: (input: ConsolidationConsolidationEliminationRuleCreateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/consolidation.elimination_rule.create",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/consolidation.elimination_rule.retire */
    consolidationConsolidationEliminationRuleRetire: (input: ConsolidationConsolidationEliminationRuleRetireInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/consolidation.elimination_rule.retire",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/consolidation.elimination_rule.review */
    consolidationConsolidationEliminationRuleReview: (input: ConsolidationConsolidationEliminationRuleReviewInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/consolidation.elimination_rule.review",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/consolidation.group.activate */
    consolidationConsolidationGroupActivate: (input: ConsolidationConsolidationGroupActivateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/consolidation.group.activate",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/consolidation.group.archive */
    consolidationConsolidationGroupArchive: (input: ConsolidationConsolidationGroupArchiveInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/consolidation.group.archive",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/consolidation.group.create */
    consolidationConsolidationGroupCreate: (input: ConsolidationConsolidationGroupCreateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/consolidation.group.create",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/consolidation.mapping.put */
    consolidationConsolidationMappingPut: (input: ConsolidationConsolidationMappingPutInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/consolidation.mapping.put",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/consolidation.mapping.retire */
    consolidationConsolidationMappingRetire: (input: ConsolidationConsolidationMappingRetireInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/consolidation.mapping.retire",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/consolidation.member.add */
    consolidationConsolidationMemberAdd: (input: ConsolidationConsolidationMemberAddInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/consolidation.member.add",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/consolidation.member.remove */
    consolidationConsolidationMemberRemove: (input: ConsolidationConsolidationMemberRemoveInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/consolidation.member.remove",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/consolidation.member.update */
    consolidationConsolidationMemberUpdate: (input: ConsolidationConsolidationMemberUpdateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/consolidation.member.update",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/consolidation.run.execute */
    consolidationConsolidationRunExecute: (input: ConsolidationConsolidationRunExecuteInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/consolidation.run.execute",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/controls.alerts.acknowledge */
    controlsControlsAlertsAcknowledge: (input: ControlsControlsAlertsAcknowledgeInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/controls.alerts.acknowledge",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/controls.definitions.register */
    controlsControlsDefinitionsRegister: (input: ControlsControlsDefinitionsRegisterInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/controls.definitions.register",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/controls.evaluate */
    controlsControlsEvaluate: (input: ControlsControlsEvaluateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/controls.evaluate",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/controls.seed */
    controlsControlsSeed: (input: ControlsControlsSeedInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/controls.seed",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/corrections.credit.apply */
    settlementsCorrectionsCreditApply: (input: SettlementsCorrectionsCreditApplyInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/corrections.credit.apply",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/corrections.credit.unwind */
    settlementsCorrectionsCreditUnwind: (input: SettlementsCorrectionsCreditUnwindInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/corrections.credit.unwind",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/corrections.payment.correct */
    settlementsCorrectionsPaymentCorrect: (input: SettlementsCorrectionsPaymentCorrectInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/corrections.payment.correct",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/corrections.payment.reverse */
    settlementsCorrectionsPaymentReverse: (input: SettlementsCorrectionsPaymentReverseInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/corrections.payment.reverse",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/corrections.refund.apply */
    settlementsCorrectionsRefundApply: (input: SettlementsCorrectionsRefundApplyInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/corrections.refund.apply",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/document_delivery.dispatch */
    integrationsDocumentDeliveryDispatch: (input: IntegrationsDocumentDeliveryDispatchInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/document_delivery.dispatch",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/document_delivery.requeue */
    integrationsDocumentDeliveryRequeue: (input: IntegrationsDocumentDeliveryRequeueInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/document_delivery.requeue",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/evidence.append_version */
    evidenceEvidenceAppendVersion: (input: EvidenceEvidenceAppendVersionInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/evidence.append_version",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/evidence.inbound.route.rotate */
    evidenceEvidenceInboundRouteRotate: (input: EvidenceEvidenceInboundRouteRotateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/evidence.inbound.route.rotate",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/evidence.inbound.sender.add */
    evidenceEvidenceInboundSenderAdd: (input: EvidenceEvidenceInboundSenderAddInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/evidence.inbound.sender.add",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/evidence.inbound.sender.remove */
    evidenceEvidenceInboundSenderRemove: (input: EvidenceEvidenceInboundSenderRemoveInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/evidence.inbound.sender.remove",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/evidence.link */
    evidenceEvidenceLink: (input: EvidenceEvidenceLinkInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/evidence.link",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/evidence.redact */
    evidenceEvidenceRedact: (input: EvidenceEvidenceRedactInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/evidence.redact",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/evidence.register */
    evidenceEvidenceRegister: (input: EvidenceEvidenceRegisterInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/evidence.register",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/evidence.set_hold */
    evidenceEvidenceSetHold: (input: EvidenceEvidenceSetHoldInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/evidence.set_hold",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/evidence.verify_link */
    evidenceEvidenceVerifyLink: (input: EvidenceEvidenceVerifyLinkInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/evidence.verify_link",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/expenses.card.clear */
    expensesExpensesCardClear: (input: ExpensesExpensesCardClearInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/expenses.card.clear",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/expenses.claim.cancel */
    expensesExpensesClaimCancel: (input: ExpensesExpensesClaimCancelInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/expenses.claim.cancel",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/expenses.claim.decide */
    expensesExpensesClaimDecide: (input: ExpensesExpensesClaimDecideInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/expenses.claim.decide",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/expenses.claim.post */
    expensesExpensesClaimPost: (input: ExpensesExpensesClaimPostInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/expenses.claim.post",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/expenses.claim.register */
    expensesExpensesClaimRegister: (input: ExpensesExpensesClaimRegisterInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/expenses.claim.register",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/expenses.claim.resolve_duplicate */
    expensesExpensesClaimResolveDuplicate: (input: ExpensesExpensesClaimResolveDuplicateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/expenses.claim.resolve_duplicate",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/expenses.claim.submit */
    expensesExpensesClaimSubmit: (input: ExpensesExpensesClaimSubmitInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/expenses.claim.submit",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/expenses.claim.sync */
    expensesExpensesClaimSync: (input: ExpensesExpensesClaimSyncInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/expenses.claim.sync",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/expenses.claim.void */
    expensesExpensesClaimVoid: (input: ExpensesExpensesClaimVoidInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/expenses.claim.void",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/expenses.policy.activate */
    expensesExpensesPolicyActivate: (input: ExpensesExpensesPolicyActivateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/expenses.policy.activate",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/expenses.policy.upsert */
    expensesExpensesPolicyUpsert: (input: ExpensesExpensesPolicyUpsertInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/expenses.policy.upsert",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/extensions.config.append */
    extensionsExtensionsConfigAppend: (input: ExtensionsExtensionsConfigAppendInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/extensions.config.append",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/extensions.config.review */
    extensionsExtensionsConfigReview: (input: ExtensionsExtensionsConfigReviewInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/extensions.config.review",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/extensions.packs.activate */
    extensionsExtensionsPacksActivate: (input: ExtensionsExtensionsPacksActivateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/extensions.packs.activate",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/extensions.packs.register */
    extensionsExtensionsPacksRegister: (input: ExtensionsExtensionsPacksRegisterInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/extensions.packs.register",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/extensions.packs.suspend */
    extensionsExtensionsPacksSuspend: (input: ExtensionsExtensionsPacksSuspendInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/extensions.packs.suspend",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/extraction.record */
    evidenceExtractionRecord: (input: EvidenceExtractionRecordInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/extraction.record",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/extraction.review */
    evidenceExtractionReview: (input: EvidenceExtractionReviewInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/extraction.review",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/fx.allocation.reverse */
    fxFxAllocationReverse: (input: FxFxAllocationReverseInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/fx.allocation.reverse",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/fx.payment.record */
    fxFxPaymentRecord: (input: FxFxPaymentRecordInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/fx.payment.record",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/fx.rates.manual */
    fxFxRatesManual: (input: FxFxRatesManualInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/fx.rates.manual",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/fx.rates.publish */
    fxFxRatesPublish: (input: FxFxRatesPublishInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/fx.rates.publish",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/fx.receipt.record */
    fxFxReceiptRecord: (input: FxFxReceiptRecordInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/fx.receipt.record",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/fx.revaluation.reverse */
    fxFxRevaluationReverse: (input: FxFxRevaluationReverseInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/fx.revaluation.reverse",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/fx.revaluation.run */
    fxFxRevaluationRun: (input: FxFxRevaluationRunInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/fx.revaluation.run",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/fx.unapplied.apply */
    fxFxUnappliedApply: (input: FxFxUnappliedApplyInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/fx.unapplied.apply",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/intercompany.counterpart.accept */
    intercompanyIntercompanyCounterpartAccept: (input: IntercompanyIntercompanyCounterpartAcceptInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/intercompany.counterpart.accept",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/intercompany.counterpart.reject */
    intercompanyIntercompanyCounterpartReject: (input: IntercompanyIntercompanyCounterpartRejectInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/intercompany.counterpart.reject",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/intercompany.operation.commit */
    intercompanyIntercompanyOperationCommit: (input: IntercompanyIntercompanyOperationCommitInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/intercompany.operation.commit",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/intercompany.operation.compensate */
    intercompanyIntercompanyOperationCompensate: (input: IntercompanyIntercompanyOperationCompensateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/intercompany.operation.compensate",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/intercompany.operation.compensation_required */
    intercompanyIntercompanyOperationCompensationRequired: (input: IntercompanyIntercompanyOperationCompensationRequiredInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/intercompany.operation.compensation_required",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/intercompany.operation.prepare */
    intercompanyIntercompanyOperationPrepare: (input: IntercompanyIntercompanyOperationPrepareInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/intercompany.operation.prepare",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/intercompany.operation.reconcile */
    intercompanyIntercompanyOperationReconcile: (input: IntercompanyIntercompanyOperationReconcileInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/intercompany.operation.reconcile",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/inventory.adjust */
    inventoryInventoryAdjust: (input: InventoryInventoryAdjustInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/inventory.adjust",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/inventory.costing_policy.set */
    inventoryInventoryCostingPolicySet: (input: InventoryInventoryCostingPolicySetInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/inventory.costing_policy.set",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/inventory.issue */
    inventoryInventoryIssue: (input: InventoryInventoryIssueInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/inventory.issue",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/inventory.item.create */
    inventoryInventoryItemCreate: (input: InventoryInventoryItemCreateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/inventory.item.create",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/inventory.item.update */
    inventoryInventoryItemUpdate: (input: InventoryInventoryItemUpdateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/inventory.item.update",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/inventory.location.create */
    inventoryInventoryLocationCreate: (input: InventoryInventoryLocationCreateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/inventory.location.create",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/inventory.receipt */
    inventoryInventoryReceipt: (input: InventoryInventoryReceiptInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/inventory.receipt",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/inventory.replenishment.set */
    inventoryInventoryReplenishmentSet: (input: InventoryInventoryReplenishmentSetInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/inventory.replenishment.set",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/inventory.reservation.release */
    inventoryInventoryReservationRelease: (input: InventoryInventoryReservationReleaseInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/inventory.reservation.release",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/inventory.reserve */
    inventoryInventoryReserve: (input: InventoryInventoryReserveInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/inventory.reserve",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/inventory.source_document.register */
    inventoryInventorySourceDocumentRegister: (input: InventoryInventorySourceDocumentRegisterInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/inventory.source_document.register",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/inventory.transfer.cancel */
    inventoryInventoryTransferCancel: (input: InventoryInventoryTransferCancelInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/inventory.transfer.cancel",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/inventory.transfer.dispatch */
    inventoryInventoryTransferDispatch: (input: InventoryInventoryTransferDispatchInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/inventory.transfer.dispatch",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/inventory.transfer.receive */
    inventoryInventoryTransferReceive: (input: InventoryInventoryTransferReceiveInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/inventory.transfer.receive",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/inventory.warehouse.create */
    inventoryInventoryWarehouseCreate: (input: InventoryInventoryWarehouseCreateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/inventory.warehouse.create",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/inventory.warehouse.deactivate */
    inventoryInventoryWarehouseDeactivate: (input: InventoryInventoryWarehouseDeactivateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/inventory.warehouse.deactivate",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/migration.activate */
    migrationMigrationActivate: (input: MigrationMigrationActivateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/migration.activate",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/migration.expand */
    migrationMigrationExpand: (input: MigrationMigrationExpandInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/migration.expand",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/migration.open */
    migrationMigrationOpen: (input: MigrationMigrationOpenInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/migration.open",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/migration.resume */
    migrationMigrationResume: (input: MigrationMigrationResumeInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/migration.resume",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/migration.rollback */
    migrationMigrationRollback: (input: MigrationMigrationRollbackInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/migration.rollback",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/migration.verify */
    migrationMigrationVerify: (input: MigrationMigrationVerifyInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/migration.verify",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/payables.allocation.apply */
    payablesPayablesAllocationApply: (input: PayablesPayablesAllocationApplyInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/payables.allocation.apply",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/payables.allocation.reverse */
    payablesPayablesAllocationReverse: (input: PayablesPayablesAllocationReverseInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/payables.allocation.reverse",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/payables.bill.cancel */
    payablesPayablesBillCancel: (input: PayablesPayablesBillCancelInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/payables.bill.cancel",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/payables.bill.decide */
    payablesPayablesBillDecide: (input: PayablesPayablesBillDecideInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/payables.bill.decide",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/payables.bill.post */
    payablesPayablesBillPost: (input: PayablesPayablesBillPostInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/payables.bill.post",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/payables.bill.register */
    payablesPayablesBillRegister: (input: PayablesPayablesBillRegisterInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/payables.bill.register",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/payables.bill.resolve_duplicate */
    payablesPayablesBillResolveDuplicate: (input: PayablesPayablesBillResolveDuplicateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/payables.bill.resolve_duplicate",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/payables.bill.submit */
    payablesPayablesBillSubmit: (input: PayablesPayablesBillSubmitInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/payables.bill.submit",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/payables.open_item.close */
    payablesPayablesOpenItemClose: (input: PayablesPayablesOpenItemCloseInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/payables.open_item.close",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/payables.open_item.hold */
    payablesPayablesOpenItemHold: (input: PayablesPayablesOpenItemHoldInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/payables.open_item.hold",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/payables.open_item.materialize */
    payablesPayablesOpenItemMaterialize: (input: PayablesPayablesOpenItemMaterializeInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/payables.open_item.materialize",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/payables.open_item.release_hold */
    payablesPayablesOpenItemReleaseHold: (input: PayablesPayablesOpenItemReleaseHoldInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/payables.open_item.release_hold",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/payables.open_item.write_off */
    payablesPayablesOpenItemWriteOff: (input: PayablesPayablesOpenItemWriteOffInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/payables.open_item.write_off",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/payments.allocation.reverse */
    settlementsPaymentsAllocationReverse: (input: SettlementsPaymentsAllocationReverseInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/payments.allocation.reverse",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/payments.approve */
    settlementsPaymentsApprove: (input: SettlementsPaymentsApproveInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/payments.approve",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/payments.chargeback.record */
    settlementsPaymentsChargebackRecord: (input: SettlementsPaymentsChargebackRecordInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/payments.chargeback.record",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/payments.payment.record */
    settlementsPaymentsPaymentRecord: (input: SettlementsPaymentsPaymentRecordInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/payments.payment.record",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/payments.prepare */
    settlementsPaymentsPrepare: (input: SettlementsPaymentsPrepareInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/payments.prepare",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/payments.receipt.record */
    settlementsPaymentsReceiptRecord: (input: SettlementsPaymentsReceiptRecordInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/payments.receipt.record",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/payments.refund.record */
    settlementsPaymentsRefundRecord: (input: SettlementsPaymentsRefundRecordInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/payments.refund.record",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/payments.release */
    settlementsPaymentsRelease: (input: SettlementsPaymentsReleaseInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/payments.release",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/payments.unapplied.apply */
    settlementsPaymentsUnappliedApply: (input: SettlementsPaymentsUnappliedApplyInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/payments.unapplied.apply",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/procurement.budget.close */
    procurementProcurementBudgetClose: (input: ProcurementProcurementBudgetCloseInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/procurement.budget.close",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/procurement.budget.create */
    procurementProcurementBudgetCreate: (input: ProcurementProcurementBudgetCreateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/procurement.budget.create",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/procurement.match.apply */
    procurementProcurementMatchApply: (input: ProcurementProcurementMatchApplyInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/procurement.match.apply",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/procurement.match.decide */
    procurementProcurementMatchDecide: (input: ProcurementProcurementMatchDecideInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/procurement.match.decide",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/procurement.match.policy.set */
    procurementProcurementMatchPolicySet: (input: ProcurementProcurementMatchPolicySetInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/procurement.match.policy.set",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/procurement.match.receive */
    procurementProcurementMatchReceive: (input: ProcurementProcurementMatchReceiveInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/procurement.match.receive",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/procurement.po.cancel */
    procurementProcurementPoCancel: (input: ProcurementProcurementPoCancelInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/procurement.po.cancel",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/procurement.po.create */
    procurementProcurementPoCreate: (input: ProcurementProcurementPoCreateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/procurement.po.create",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/procurement.po.decide */
    procurementProcurementPoDecide: (input: ProcurementProcurementPoDecideInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/procurement.po.decide",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/procurement.po.mark_billed */
    procurementProcurementPoMarkBilled: (input: ProcurementProcurementPoMarkBilledInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/procurement.po.mark_billed",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/procurement.po.mark_paid */
    procurementProcurementPoMarkPaid: (input: ProcurementProcurementPoMarkPaidInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/procurement.po.mark_paid",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/procurement.po.retry_commit */
    procurementProcurementPoRetryCommit: (input: ProcurementProcurementPoRetryCommitInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/procurement.po.retry_commit",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/procurement.po.submit */
    procurementProcurementPoSubmit: (input: ProcurementProcurementPoSubmitInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/procurement.po.submit",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/procurement.receipt.decide_tolerance */
    procurementProcurementReceiptDecideTolerance: (input: ProcurementProcurementReceiptDecideToleranceInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/procurement.receipt.decide_tolerance",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/procurement.receipt.receive */
    procurementProcurementReceiptReceive: (input: ProcurementProcurementReceiptReceiveInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/procurement.receipt.receive",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/procurement.receipt.record */
    procurementProcurementReceiptRecord: (input: ProcurementProcurementReceiptRecordInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/procurement.receipt.record",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/procurement.requisition.cancel */
    procurementProcurementRequisitionCancel: (input: ProcurementProcurementRequisitionCancelInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/procurement.requisition.cancel",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/procurement.requisition.convert */
    procurementProcurementRequisitionConvert: (input: ProcurementProcurementRequisitionConvertInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/procurement.requisition.convert",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/procurement.requisition.create */
    procurementProcurementRequisitionCreate: (input: ProcurementProcurementRequisitionCreateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/procurement.requisition.create",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/procurement.requisition.decide */
    procurementProcurementRequisitionDecide: (input: ProcurementProcurementRequisitionDecideInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/procurement.requisition.decide",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/procurement.requisition.retry_reserve */
    procurementProcurementRequisitionRetryReserve: (input: ProcurementProcurementRequisitionRetryReserveInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/procurement.requisition.retry_reserve",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/procurement.requisition.submit */
    procurementProcurementRequisitionSubmit: (input: ProcurementProcurementRequisitionSubmitInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/procurement.requisition.submit",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.allocation.run */
    projectsProjectsAllocationRun: (input: ProjectsProjectsAllocationRunInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.allocation.run",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.budget.close */
    projectsProjectsBudgetClose: (input: ProjectsProjectsBudgetCloseInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.budget.close",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.budget.create */
    projectsProjectsBudgetCreate: (input: ProjectsProjectsBudgetCreateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.budget.create",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.commitment.cancel */
    projectsProjectsCommitmentCancel: (input: ProjectsProjectsCommitmentCancelInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.commitment.cancel",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.commitment.commit */
    projectsProjectsCommitmentCommit: (input: ProjectsProjectsCommitmentCommitInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.commitment.commit",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.commitment.consume */
    projectsProjectsCommitmentConsume: (input: ProjectsProjectsCommitmentConsumeInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.commitment.consume",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.commitment.create */
    projectsProjectsCommitmentCreate: (input: ProjectsProjectsCommitmentCreateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.commitment.create",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.commitment.release */
    projectsProjectsCommitmentRelease: (input: ProjectsProjectsCommitmentReleaseInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.commitment.release",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.commitment.submit */
    projectsProjectsCommitmentSubmit: (input: ProjectsProjectsCommitmentSubmitInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.commitment.submit",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.cost.create */
    projectsProjectsCostCreate: (input: ProjectsProjectsCostCreateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.cost.create",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.cost.transition */
    projectsProjectsCostTransition: (input: ProjectsProjectsCostTransitionInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.cost.transition",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.cost_center.create */
    projectsProjectsCostCenterCreate: (input: ProjectsProjectsCostCenterCreateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.cost_center.create",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.driver.create */
    projectsProjectsDriverCreate: (input: ProjectsProjectsDriverCreateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.driver.create",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.driver.retire */
    projectsProjectsDriverRetire: (input: ProjectsProjectsDriverRetireInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.driver.retire",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.entry.mark_billed */
    projectsProjectsEntryMarkBilled: (input: ProjectsProjectsEntryMarkBilledInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.entry.mark_billed",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.milestone.create */
    projectsProjectsMilestoneCreate: (input: ProjectsProjectsMilestoneCreateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.milestone.create",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.milestone.transition */
    projectsProjectsMilestoneTransition: (input: ProjectsProjectsMilestoneTransitionInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.milestone.transition",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.pnl */
    projectsProjectsPnl: (input: ProjectsProjectsPnlInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.pnl",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.pnl.worker */
    projectsProjectsPnlWorker: (input: ProjectsProjectsPnlWorkerInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.pnl.worker",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.project.create */
    projectsProjectsProjectCreate: (input: ProjectsProjectsProjectCreateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.project.create",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.project.transition */
    projectsProjectsProjectTransition: (input: ProjectsProjectsProjectTransitionInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.project.transition",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.rate_profile.create */
    projectsProjectsRateProfileCreate: (input: ProjectsProjectsRateProfileCreateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.rate_profile.create",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.rate_profile.retire */
    projectsProjectsRateProfileRetire: (input: ProjectsProjectsRateProfileRetireInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.rate_profile.retire",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.rate_version.create */
    projectsProjectsRateVersionCreate: (input: ProjectsProjectsRateVersionCreateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.rate_version.create",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.rate_version.transition */
    projectsProjectsRateVersionTransition: (input: ProjectsProjectsRateVersionTransitionInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.rate_version.transition",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.recurring.add_version */
    projectsProjectsRecurringAddVersion: (input: ProjectsProjectsRecurringAddVersionInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.recurring.add_version",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.recurring.cancel */
    projectsProjectsRecurringCancel: (input: ProjectsProjectsRecurringCancelInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.recurring.cancel",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.recurring.create */
    projectsProjectsRecurringCreate: (input: ProjectsProjectsRecurringCreateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.recurring.create",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.recurring.generate */
    projectsProjectsRecurringGenerate: (input: ProjectsProjectsRecurringGenerateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.recurring.generate",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.recurring.renew */
    projectsProjectsRecurringRenew: (input: ProjectsProjectsRecurringRenewInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.recurring.renew",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.recurring.repair */
    projectsProjectsRecurringRepair: (input: ProjectsProjectsRecurringRepairInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.recurring.repair",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.recurring.scan */
    projectsProjectsRecurringScan: (input: ProjectsProjectsRecurringScanInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.recurring.scan",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.recurring.transition */
    projectsProjectsRecurringTransition: (input: ProjectsProjectsRecurringTransitionInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.recurring.transition",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.recurring.usage */
    projectsProjectsRecurringUsage: (input: ProjectsProjectsRecurringUsageInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.recurring.usage",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.time.create */
    projectsProjectsTimeCreate: (input: ProjectsProjectsTimeCreateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.time.create",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.time.price */
    projectsProjectsTimePrice: (input: ProjectsProjectsTimePriceInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.time.price",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.time.transition */
    projectsProjectsTimeTransition: (input: ProjectsProjectsTimeTransitionInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.time.transition",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.wip.evaluate */
    projectsProjectsWipEvaluate: (input: ProjectsProjectsWipEvaluateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.wip.evaluate",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.wip.recognize */
    projectsProjectsWipRecognize: (input: ProjectsProjectsWipRecognizeInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.wip.recognize",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.wip.recognize.request */
    projectsProjectsWipRecognizeRequest: (input: ProjectsProjectsWipRecognizeRequestInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.wip.recognize.request",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.wip_policy.create */
    projectsProjectsWipPolicyCreate: (input: ProjectsProjectsWipPolicyCreateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.wip_policy.create",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/projects.wip_policy.retire */
    projectsProjectsWipPolicyRetire: (input: ProjectsProjectsWipPolicyRetireInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/projects.wip_policy.retire",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/psp.connection.activate */
    integrationsPspConnectionActivate: (input: IntegrationsPspConnectionActivateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/psp.connection.activate",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/psp.connection.open */
    integrationsPspConnectionOpen: (input: IntegrationsPspConnectionOpenInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/psp.connection.open",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/psp.connection.request_activation */
    integrationsPspConnectionRequestActivation: (input: IntegrationsPspConnectionRequestActivationInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/psp.connection.request_activation",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/psp.dispatch.attest */
    integrationsPspDispatchAttest: (input: IntegrationsPspDispatchAttestInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/psp.dispatch.attest",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/psp.dispatch.reconcile */
    integrationsPspDispatchReconcile: (input: IntegrationsPspDispatchReconcileInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/psp.dispatch.reconcile",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/psp.dispatch.submit */
    integrationsPspDispatchSubmit: (input: IntegrationsPspDispatchSubmitInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/psp.dispatch.submit",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/psp.settlement.land */
    integrationsPspSettlementLand: (input: IntegrationsPspSettlementLandInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/psp.settlement.land",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/psp.settlement.pull */
    integrationsPspSettlementPull: (input: IntegrationsPspSettlementPullInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/psp.settlement.pull",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/psp.webhook.receive */
    integrationsPspWebhookReceive: (input: IntegrationsPspWebhookReceiveInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/psp.webhook.receive",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/receivables.allocation.apply */
    receivablesReceivablesAllocationApply: (input: ReceivablesReceivablesAllocationApplyInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/receivables.allocation.apply",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/receivables.allocation.reverse */
    receivablesReceivablesAllocationReverse: (input: ReceivablesReceivablesAllocationReverseInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/receivables.allocation.reverse",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/receivables.open_item.close */
    receivablesReceivablesOpenItemClose: (input: ReceivablesReceivablesOpenItemCloseInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/receivables.open_item.close",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/receivables.open_item.dispute */
    receivablesReceivablesOpenItemDispute: (input: ReceivablesReceivablesOpenItemDisputeInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/receivables.open_item.dispute",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/receivables.open_item.materialize */
    receivablesReceivablesOpenItemMaterialize: (input: ReceivablesReceivablesOpenItemMaterializeInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/receivables.open_item.materialize",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/receivables.open_item.promise */
    receivablesReceivablesOpenItemPromise: (input: ReceivablesReceivablesOpenItemPromiseInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/receivables.open_item.promise",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/receivables.open_item.resolve_dispute */
    receivablesReceivablesOpenItemResolveDispute: (input: ReceivablesReceivablesOpenItemResolveDisputeInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/receivables.open_item.resolve_dispute",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/receivables.open_item.write_off */
    receivablesReceivablesOpenItemWriteOff: (input: ReceivablesReceivablesOpenItemWriteOffInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/receivables.open_item.write_off",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/receivables.quote.convert */
    receivablesReceivablesQuoteConvert: (input: ReceivablesReceivablesQuoteConvertInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/receivables.quote.convert",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/recon.adjustment.record */
    reconciliationReconAdjustmentRecord: (input: ReconciliationReconAdjustmentRecordInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/recon.adjustment.record",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/recon.candidates.generate */
    reconciliationReconCandidatesGenerate: (input: ReconciliationReconCandidatesGenerateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/recon.candidates.generate",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/recon.line.ignore */
    reconciliationReconLineIgnore: (input: ReconciliationReconLineIgnoreInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/recon.line.ignore",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/recon.line.park */
    reconciliationReconLinePark: (input: ReconciliationReconLineParkInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/recon.line.park",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/recon.match.commit */
    reconciliationReconMatchCommit: (input: ReconciliationReconMatchCommitInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/recon.match.commit",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/recon.match.confirm */
    reconciliationReconMatchConfirm: (input: ReconciliationReconMatchConfirmInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/recon.match.confirm",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/recon.match.reject */
    reconciliationReconMatchReject: (input: ReconciliationReconMatchRejectInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/recon.match.reject",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/recon.match.reverse */
    reconciliationReconMatchReverse: (input: ReconciliationReconMatchReverseInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/recon.match.reverse",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/recon.session.close */
    reconciliationReconSessionClose: (input: ReconciliationReconSessionCloseInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/recon.session.close",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/recon.session.open */
    reconciliationReconSessionOpen: (input: ReconciliationReconSessionOpenInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/recon.session.open",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/revenue.billing.execute */
    revenueRevenueBillingExecute: (input: RevenueRevenueBillingExecuteInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/revenue.billing.execute",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/revenue.contract.activate */
    revenueRevenueContractActivate: (input: RevenueRevenueContractActivateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/revenue.contract.activate",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/revenue.contract.cancel */
    revenueRevenueContractCancel: (input: RevenueRevenueContractCancelInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/revenue.contract.cancel",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/revenue.contract.complete */
    revenueRevenueContractComplete: (input: RevenueRevenueContractCompleteInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/revenue.contract.complete",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/revenue.contract.create */
    revenueRevenueContractCreate: (input: RevenueRevenueContractCreateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/revenue.contract.create",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/revenue.contract.modify */
    revenueRevenueContractModify: (input: RevenueRevenueContractModifyInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/revenue.contract.modify",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/revenue.contract.position */
    revenueRevenueContractPosition: (input: RevenueRevenueContractPositionInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/revenue.contract.position",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/revenue.credit.issue */
    revenueRevenueCreditIssue: (input: RevenueRevenueCreditIssueInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/revenue.credit.issue",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/revenue.recognition.execute */
    revenueRevenueRecognitionExecute: (input: RevenueRevenueRecognitionExecuteInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/revenue.recognition.execute",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/revenue.schedule.scan */
    revenueRevenueScheduleScan: (input: RevenueRevenueScheduleScanInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/revenue.schedule.scan",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/sales.delivery.record */
    salesSalesDeliveryRecord: (input: SalesSalesDeliveryRecordInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/sales.delivery.record",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/sales.delivery.return */
    salesSalesDeliveryReturn: (input: SalesSalesDeliveryReturnInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/sales.delivery.return",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/sales.order.cancel */
    salesSalesOrderCancel: (input: SalesSalesOrderCancelInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/sales.order.cancel",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/sales.order.close */
    salesSalesOrderClose: (input: SalesSalesOrderCloseInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/sales.order.close",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/sales.order.confirm */
    salesSalesOrderConfirm: (input: SalesSalesOrderConfirmInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/sales.order.confirm",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/sales.order.create */
    salesSalesOrderCreate: (input: SalesSalesOrderCreateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/sales.order.create",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/sales.order.invoice */
    salesSalesOrderInvoice: (input: SalesSalesOrderInvoiceInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/sales.order.invoice",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/sales.order.update */
    salesSalesOrderUpdate: (input: SalesSalesOrderUpdateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/sales.order.update",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/simulation.scenario.apply */
    simulationSimulationScenarioApply: (input: SimulationSimulationScenarioApplyInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/simulation.scenario.apply",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/simulation.scenario.open */
    simulationSimulationScenarioOpen: (input: SimulationSimulationScenarioOpenInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/simulation.scenario.open",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/simulation.scenario.post */
    simulationSimulationScenarioPost: (input: SimulationSimulationScenarioPostInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/simulation.scenario.post",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/simulation.scenario.run */
    simulationSimulationScenarioRun: (input: SimulationSimulationScenarioRunInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/simulation.scenario.run",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/temporal.snapshot.capture */
    temporalTemporalSnapshotCapture: (input: TemporalTemporalSnapshotCaptureInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/temporal.snapshot.capture",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/treasury.assumptions.register */
    treasuryTreasuryAssumptionsRegister: (input: TreasuryTreasuryAssumptionsRegisterInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/treasury.assumptions.register",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/treasury.assumptions.withdraw */
    treasuryTreasuryAssumptionsWithdraw: (input: TreasuryTreasuryAssumptionsWithdrawInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/treasury.assumptions.withdraw",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/treasury.cash_accounts.declare */
    treasuryTreasuryCashAccountsDeclare: (input: TreasuryTreasuryCashAccountsDeclareInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/treasury.cash_accounts.declare",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/treasury.forecast.run */
    treasuryTreasuryForecastRun: (input: TreasuryTreasuryForecastRunInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/treasury.forecast.run",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/treasury.scenario.evaluate */
    treasuryTreasuryScenarioEvaluate: (input: TreasuryTreasuryScenarioEvaluateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/treasury.scenario.evaluate",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/treasury.suggestions.apply */
    treasuryTreasurySuggestionsApply: (input: TreasuryTreasurySuggestionsApplyInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/treasury.suggestions.apply",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/treasury.suggestions.propose */
    treasuryTreasurySuggestionsPropose: (input: TreasuryTreasurySuggestionsProposeInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/treasury.suggestions.propose",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/workflow.approval.decide */
    workflowWorkflowApprovalDecide: (input: WorkflowWorkflowApprovalDecideInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/workflow.approval.decide",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/workflow.approval.request */
    workflowWorkflowApprovalRequest: (input: WorkflowWorkflowApprovalRequestInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/workflow.approval.request",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/workflow.approval.revoke */
    workflowWorkflowApprovalRevoke: (input: WorkflowWorkflowApprovalRevokeInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/workflow.approval.revoke",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/workflow.approvals.expire_overdue */
    workflowWorkflowApprovalsExpireOverdue: (input: WorkflowWorkflowApprovalsExpireOverdueInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/workflow.approvals.expire_overdue",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/workflow.dead_letter.resolve */
    workflowWorkflowDeadLetterResolve: (input: WorkflowWorkflowDeadLetterResolveInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/workflow.dead_letter.resolve",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/workflow.execute */
    workflowWorkflowExecute: (input: WorkflowWorkflowExecuteInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/workflow.execute",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/workflow.policy.activate */
    workflowWorkflowPolicyActivate: (input: WorkflowWorkflowPolicyActivateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/workflow.policy.activate",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/workflow.policy.evaluate */
    workflowWorkflowPolicyEvaluate: (input: WorkflowWorkflowPolicyEvaluateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/workflow.policy.evaluate",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/workflow.policy.upsert_set */
    workflowWorkflowPolicyUpsertSet: (input: WorkflowWorkflowPolicyUpsertSetInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/workflow.policy.upsert_set",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/workflow.preview.create */
    workflowWorkflowPreviewCreate: (input: WorkflowWorkflowPreviewCreateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/workflow.preview.create",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/workflow.previews.expire_overdue */
    workflowWorkflowPreviewsExpireOverdue: (input: WorkflowWorkflowPreviewsExpireOverdueInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/workflow.previews.expire_overdue",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/workflow.workitem.claim */
    workflowWorkflowWorkitemClaim: (input: WorkflowWorkflowWorkitemClaimInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/workflow.workitem.claim",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/workflow.workitem.claim_next */
    workflowWorkflowWorkitemClaimNext: (input: WorkflowWorkflowWorkitemClaimNextInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/workflow.workitem.claim_next",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/workflow.workitem.create */
    workflowWorkflowWorkitemCreate: (input: WorkflowWorkflowWorkitemCreateInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/workflow.workitem.create",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/workflow.workitem.transition */
    workflowWorkflowWorkitemTransition: (input: WorkflowWorkflowWorkitemTransitionInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/workflow.workitem.transition",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
    /** POST /api/v2/finance/commands/workflow.workitems.sync_dead_letters */
    workflowWorkflowWorkitemsSyncDeadLetters: (input: WorkflowWorkflowWorkitemsSyncDeadLettersInput, idempotencyKey: string, options: CallOptions = {}) =>
      requestJson<ExecutionResult>("/api/v2/finance/commands/workflow.workitems.sync_dead_letters",
        { method: "POST", body: JSON.stringify({ idempotency_key: idempotencyKey, payload: input }) }, options),
  },
  reads: {
    /** GET /api/v2/finance/reads/consolidation/get_group */
    readConsolidationGetGroup: (params: ConsolidationGetGroupParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/consolidation/get_group" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/consolidation/get_run */
    readConsolidationGetRun: (params: ConsolidationGetRunParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/consolidation/get_run" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/consolidation/list_runs */
    readConsolidationListRuns: (params: ConsolidationListRunsParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/consolidation/list_runs" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/controls/list_findings */
    readControlsListFindings: (params: ControlsListFindingsParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/controls/list_findings" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/controls/get_finding */
    readControlsGetFinding: (params: ControlsGetFindingParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/controls/get_finding" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/controls/list_evaluations */
    readControlsListEvaluations: (params: ControlsListEvaluationsParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/controls/list_evaluations" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/controls/list_definitions */
    readControlsListDefinitions: (params: ControlsListDefinitionsParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/controls/list_definitions" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/copilot/get_automation */
    readCopilotGetAutomation: (params: CopilotGetAutomationParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/copilot/get_automation" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/copilot/list_automations */
    readCopilotListAutomations: (params: CopilotListAutomationsParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/copilot/list_automations" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/copilot/list_my_memory_notes */
    readCopilotListMyMemoryNotes: (params: CopilotListMyMemoryNotesParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/copilot/list_my_memory_notes" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/copilot/get_eval_dataset */
    readCopilotGetEvalDataset: (params: CopilotGetEvalDatasetParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/copilot/get_eval_dataset" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/copilot/get_eval_run */
    readCopilotGetEvalRun: (params: CopilotGetEvalRunParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/copilot/get_eval_run" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/copilot/automation_jobs */
    readCopilotAutomationJobs: (params: CopilotAutomationJobsParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/copilot/automation_jobs" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/copilot/preview_record */
    readCopilotPreviewRecord: (params: CopilotPreviewRecordParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/copilot/preview_record" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/copilot/preview_confirm_match */
    readCopilotPreviewConfirmMatch: (params: CopilotPreviewConfirmMatchParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/copilot/preview_confirm_match" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/copilot/preview_correct_document */
    readCopilotPreviewCorrectDocument: (params: CopilotPreviewCorrectDocumentParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/copilot/preview_correct_document" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/copilot/statement */
    readCopilotStatement: (params: CopilotStatementParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/copilot/statement" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/evidence/get_object */
    readEvidenceGetObject: (params: EvidenceGetObjectParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/evidence/get_object" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/evidence/list_objects */
    readEvidenceListObjects: (params: EvidenceListObjectsParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/evidence/list_objects" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/evidence/list_versions */
    readEvidenceListVersions: (params: EvidenceListVersionsParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/evidence/list_versions" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/evidence/list_extraction_runs */
    readEvidenceListExtractionRuns: (params: EvidenceListExtractionRunsParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/evidence/list_extraction_runs" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/evidence/get_extraction_run */
    readEvidenceGetExtractionRun: (params: EvidenceGetExtractionRunParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/evidence/get_extraction_run" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/evidence/inbound_email */
    readEvidenceInboundEmail: (params: EvidenceInboundEmailParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/evidence/inbound_email" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/extensions/list_packs */
    readExtensionsListPacks: (params: ExtensionsListPacksParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/extensions/list_packs" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/extensions/get_pack */
    readExtensionsGetPack: (params: ExtensionsGetPackParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/extensions/get_pack" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/extensions/list_capabilities */
    readExtensionsListCapabilities: (params: ExtensionsListCapabilitiesParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/extensions/list_capabilities" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/extensions/list_activations */
    readExtensionsListActivations: (params: ExtensionsListActivationsParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/extensions/list_activations" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/fx/get_rate_version */
    readFxGetRateVersion: (params: FxGetRateVersionParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/fx/get_rate_version" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/fx/get_revaluation */
    readFxGetRevaluation: (params: FxGetRevaluationParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/fx/get_revaluation" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/intercompany/get_operation */
    readIntercompanyGetOperation: (params: IntercompanyGetOperationParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/intercompany/get_operation" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/intercompany/list_operations */
    readIntercompanyListOperations: (params: IntercompanyListOperationsParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/intercompany/list_operations" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/inventory/get_item */
    readInventoryGetItem: (params: InventoryGetItemParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/inventory/get_item" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/inventory/get_balance */
    readInventoryGetBalance: (params: InventoryGetBalanceParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/inventory/get_balance" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/inventory/list_balances */
    readInventoryListBalances: (params: InventoryListBalancesParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/inventory/list_balances" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/inventory/get_movement */
    readInventoryGetMovement: (params: InventoryGetMovementParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/inventory/get_movement" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/inventory/list_movements */
    readInventoryListMovements: (params: InventoryListMovementsParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/inventory/list_movements" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/inventory/get_reservation */
    readInventoryGetReservation: (params: InventoryGetReservationParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/inventory/get_reservation" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/inventory/list_reservations */
    readInventoryListReservations: (params: InventoryListReservationsParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/inventory/list_reservations" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/inventory/get_transfer */
    readInventoryGetTransfer: (params: InventoryGetTransferParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/inventory/get_transfer" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/inventory/list_transfers */
    readInventoryListTransfers: (params: InventoryListTransfersParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/inventory/list_transfers" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/inventory/get_costing_policy */
    readInventoryGetCostingPolicy: (params: InventoryGetCostingPolicyParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/inventory/get_costing_policy" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/payables/get_bill */
    readPayablesGetBill: (params: PayablesGetBillParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/payables/get_bill" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/payables/list_bills */
    readPayablesListBills: (params: PayablesListBillsParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/payables/list_bills" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/payables/get_open_item */
    readPayablesGetOpenItem: (params: PayablesGetOpenItemParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/payables/get_open_item" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/payables/get_open_item_by_header */
    readPayablesGetOpenItemByHeader: (params: PayablesGetOpenItemByHeaderParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/payables/get_open_item_by_header" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/payables/list_open_items */
    readPayablesListOpenItems: (params: PayablesListOpenItemsParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/payables/list_open_items" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/payables/get_settlement */
    readPayablesGetSettlement: (params: PayablesGetSettlementParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/payables/get_settlement" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/payables/vendor_statement */
    readPayablesVendorStatement: (params: PayablesVendorStatementParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/payables/vendor_statement" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/procurement/get_match */
    readProcurementGetMatch: (params: ProcurementGetMatchParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/procurement/get_match" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/procurement/match_tie_out */
    readProcurementMatchTieOut: (params: ProcurementMatchTieOutParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/procurement/match_tie_out" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/procurement/get_requisition */
    readProcurementGetRequisition: (params: ProcurementGetRequisitionParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/procurement/get_requisition" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/procurement/get_po */
    readProcurementGetPo: (params: ProcurementGetPoParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/procurement/get_po" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/procurement/get_receipt */
    readProcurementGetReceipt: (params: ProcurementGetReceiptParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/procurement/get_receipt" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/procurement/list_po_receipts */
    readProcurementListPoReceipts: (params: ProcurementListPoReceiptsParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/procurement/list_po_receipts" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/procurement/get_budget */
    readProcurementGetBudget: (params: ProcurementGetBudgetParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/procurement/get_budget" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/receivables/get_open_item */
    readReceivablesGetOpenItem: (params: ReceivablesGetOpenItemParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/receivables/get_open_item" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/receivables/get_open_item_by_header */
    readReceivablesGetOpenItemByHeader: (params: ReceivablesGetOpenItemByHeaderParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/receivables/get_open_item_by_header" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/receivables/list_open_items */
    readReceivablesListOpenItems: (params: ReceivablesListOpenItemsParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/receivables/list_open_items" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/receivables/get_settlement */
    readReceivablesGetSettlement: (params: ReceivablesGetSettlementParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/receivables/get_settlement" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/reporting/ar_aging */
    readReportingArAging: (params: ReportingArAgingParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/reporting/ar_aging" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/reporting/ap_aging */
    readReportingApAging: (params: ReportingApAgingParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/reporting/ap_aging" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/reporting/customer_statement */
    readReportingCustomerStatement: (params: ReportingCustomerStatementParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/reporting/customer_statement" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/reporting/vendor_statement */
    readReportingVendorStatement: (params: ReportingVendorStatementParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/reporting/vendor_statement" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/reporting/control_tie_out */
    readReportingControlTieOut: (params: ReportingControlTieOutParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/reporting/control_tie_out" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/reporting/money_snapshot */
    readReportingMoneySnapshot: (params: ReportingMoneySnapshotParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/reporting/money_snapshot" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/settlements/get_payment */
    readSettlementsGetPayment: (params: SettlementsGetPaymentParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/settlements/get_payment" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/settlements/get_intent */
    readSettlementsGetIntent: (params: SettlementsGetIntentParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/settlements/get_intent" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/simulation/get_scenario */
    readSimulationGetScenario: (params: SimulationGetScenarioParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/simulation/get_scenario" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/simulation/list_scenarios */
    readSimulationListScenarios: (params: SimulationListScenariosParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/simulation/list_scenarios" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/simulation/list_batches */
    readSimulationListBatches: (params: SimulationListBatchesParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/simulation/list_batches" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/simulation/list_runs */
    readSimulationListRuns: (params: SimulationListRunsParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/simulation/list_runs" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/simulation/get_diff_report */
    readSimulationGetDiffReport: (params: SimulationGetDiffReportParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/simulation/get_diff_report" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/simulation/list_proposals */
    readSimulationListProposals: (params: SimulationListProposalsParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/simulation/list_proposals" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/temporal/get_manifest */
    readTemporalGetManifest: (params: TemporalGetManifestParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/temporal/get_manifest" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/temporal/list_manifests */
    readTemporalListManifests: (params: TemporalListManifestsParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/temporal/list_manifests" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/temporal/account_activity */
    readTemporalAccountActivity: (params: TemporalAccountActivityParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/temporal/account_activity" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/temporal/journal_lines */
    readTemporalJournalLines: (params: TemporalJournalLinesParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/temporal/journal_lines" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/temporal/lineage_drilldown */
    readTemporalLineageDrilldown: (params: TemporalLineageDrilldownParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/temporal/lineage_drilldown" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/temporal/coverage_report */
    readTemporalCoverageReport: (params: TemporalCoverageReportParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/temporal/coverage_report" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/treasury/cash_positions */
    readTreasuryCashPositions: (params: TreasuryCashPositionsParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/treasury/cash_positions" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/treasury/get_forecast */
    readTreasuryGetForecast: (params: TreasuryGetForecastParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/treasury/get_forecast" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/treasury/list_forecast_runs */
    readTreasuryListForecastRuns: (params: TreasuryListForecastRunsParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/treasury/list_forecast_runs" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/treasury/list_scenario_evaluations */
    readTreasuryListScenarioEvaluations: (params: TreasuryListScenarioEvaluationsParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/treasury/list_scenario_evaluations" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/treasury/list_suggestions */
    readTreasuryListSuggestions: (params: TreasuryListSuggestionsParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/treasury/list_suggestions" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/treasury/list_cash_accounts */
    readTreasuryListCashAccounts: (params: TreasuryListCashAccountsParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/treasury/list_cash_accounts" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/treasury/list_assumptions */
    readTreasuryListAssumptions: (params: TreasuryListAssumptionsParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/treasury/list_assumptions" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/workflow/get_approval */
    readWorkflowGetApproval: (params: WorkflowGetApprovalParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/workflow/get_approval" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/workflow/list_approvals */
    readWorkflowListApprovals: (params: WorkflowListApprovalsParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/workflow/list_approvals" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/workflow/list_approval_steps */
    readWorkflowListApprovalSteps: (params: WorkflowListApprovalStepsParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/workflow/list_approval_steps" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/workflow/get_work_item */
    readWorkflowGetWorkItem: (params: WorkflowGetWorkItemParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/workflow/get_work_item" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/workflow/list_work_items */
    readWorkflowListWorkItems: (params: WorkflowListWorkItemsParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/workflow/list_work_items" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/workflow/get_preview */
    readWorkflowGetPreview: (params: WorkflowGetPreviewParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/workflow/get_preview" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/workflow/list_previews */
    readWorkflowListPreviews: (params: WorkflowListPreviewsParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/workflow/list_previews" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/workflow/get_policy_set */
    readWorkflowGetPolicySet: (params: WorkflowGetPolicySetParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/workflow/get_policy_set" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/workflow/list_policy_decisions */
    readWorkflowListPolicyDecisions: (params: WorkflowListPolicyDecisionsParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/workflow/list_policy_decisions" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/workflow/list_policy_rules */
    readWorkflowListPolicyRules: (params: WorkflowListPolicyRulesParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/workflow/list_policy_rules" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/assets/get_version */
    readAssetsGetVersion: (params: AssetsGetVersionParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/assets/get_version" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/assets/current_version */
    readAssetsCurrentVersion: (params: AssetsCurrentVersionParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/assets/current_version" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/assets/get_profile */
    readAssetsGetProfile: (params: AssetsGetProfileParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/assets/get_profile" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/banking/get_import */
    readBankingGetImport: (params: BankingGetImportParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/banking/get_import" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/books/get_map */
    readBooksGetMap: (params: BooksGetMapParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/books/get_map" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/books/active_map_for */
    readBooksActiveMapFor: (params: BooksActiveMapForParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/books/active_map_for" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/close/get_definition */
    readCloseGetDefinition: (params: CloseGetDefinitionParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/close/get_definition" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/close/get_definition_by_code */
    readCloseGetDefinitionByCode: (params: CloseGetDefinitionByCodeParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/close/get_definition_by_code" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/close/list_definitions */
    readCloseListDefinitions: (params: CloseListDefinitionsParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/close/list_definitions" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/close/list_checks */
    readCloseListChecks: (params: CloseListChecksParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/close/list_checks" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/close/get_run */
    readCloseGetRun: (params: CloseGetRunParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/close/get_run" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/close/snapshots_for_run */
    readCloseSnapshotsForRun: (params: CloseSnapshotsForRunParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/close/snapshots_for_run" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/close/get_epoch */
    readCloseGetEpoch: (params: CloseGetEpochParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/close/get_epoch" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/commands/list_audit_for_command */
    readCommandsListAuditForCommand: (params: CommandsListAuditForCommandParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/commands/list_audit_for_command" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/commands/list_effects */
    readCommandsListEffects: (params: CommandsListEffectsParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/commands/list_effects" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/commands/read_receipt */
    readCommandsReadReceipt: (params: CommandsReadReceiptParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/commands/read_receipt" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/commands/get_receipt */
    readCommandsGetReceipt: (params: CommandsGetReceiptParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/commands/get_receipt" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/commercial/load_journal_mirror */
    readCommercialLoadJournalMirror: (params: CommercialLoadJournalMirrorParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/commercial/load_journal_mirror" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/commercial/get_series */
    readCommercialGetSeries: (params: CommercialGetSeriesParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/commercial/get_series" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/commercial/get_header */
    readCommercialGetHeader: (params: CommercialGetHeaderParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/commercial/get_header" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/commercial/list_lines */
    readCommercialListLines: (params: CommercialListLinesParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/commercial/list_lines" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/commercial/load_tax_code */
    readCommercialLoadTaxCode: (params: CommercialLoadTaxCodeParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/commercial/load_tax_code" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/commercial/get_by_key */
    readCommercialGetByKey: (params: CommercialGetByKeyParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/commercial/get_by_key" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/commercial/get_by_label */
    readCommercialGetByLabel: (params: CommercialGetByLabelParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/commercial/get_by_label" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/commercial/current_revision */
    readCommercialCurrentRevision: (params: CommercialCurrentRevisionParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/commercial/current_revision" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/commercial/get_item */
    readCommercialGetItem: (params: CommercialGetItemParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/commercial/get_item" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/commercial/get_item_by_id */
    readCommercialGetItemById: (params: CommercialGetItemByIdParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/commercial/get_item_by_id" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/commercial/get_uom */
    readCommercialGetUom: (params: CommercialGetUomParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/commercial/get_uom" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/commercial/get_price */
    readCommercialGetPrice: (params: CommercialGetPriceParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/commercial/get_price" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/commercial/get_by_external_ref */
    readCommercialGetByExternalRef: (params: CommercialGetByExternalRefParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/commercial/get_by_external_ref" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/consolidation/list_members */
    readConsolidationListMembers: (params: ConsolidationListMembersParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/consolidation/list_members" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/consolidation/get_member */
    readConsolidationGetMember: (params: ConsolidationGetMemberParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/consolidation/get_member" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/consolidation/list_mappings */
    readConsolidationListMappings: (params: ConsolidationListMappingsParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/consolidation/list_mappings" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/consolidation/list_rules */
    readConsolidationListRules: (params: ConsolidationListRulesParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/consolidation/list_rules" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/consolidation/get_rule */
    readConsolidationGetRule: (params: ConsolidationGetRuleParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/consolidation/get_rule" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/consolidation/list_run_sources */
    readConsolidationListRunSources: (params: ConsolidationListRunSourcesParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/consolidation/list_run_sources" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/consolidation/drilldown_lines */
    readConsolidationDrilldownLines: (params: ConsolidationDrilldownLinesParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/consolidation/drilldown_lines" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/consolidation/list_run_eliminations */
    readConsolidationListRunEliminations: (params: ConsolidationListRunEliminationsParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/consolidation/list_run_eliminations" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/consolidation/read_source */
    readConsolidationReadSource: (params: ConsolidationReadSourceParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/consolidation/read_source" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/consolidation/current_head */
    readConsolidationCurrentHead: (params: ConsolidationCurrentHeadParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/consolidation/current_head" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/context/get_book */
    readContextGetBook: (params: ContextGetBookParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/context/get_book" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/context/get_book_by_code */
    readContextGetBookByCode: (params: ContextGetBookByCodeParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/context/get_book_by_code" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/context/active_primary_book */
    readContextActivePrimaryBook: (params: ContextActivePrimaryBookParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/context/active_primary_book" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/context/get_fiscal_period */
    readContextGetFiscalPeriod: (params: ContextGetFiscalPeriodParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/context/get_fiscal_period" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/context/get_entity_profile */
    readContextGetEntityProfile: (params: ContextGetEntityProfileParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/context/get_entity_profile" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/evidence/fetch_in_scope */
    readEvidenceFetchInScope: (params: EvidenceFetchInScopeParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/evidence/fetch_in_scope" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/evidence/list_for_object */
    readEvidenceListForObject: (params: EvidenceListForObjectParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/evidence/list_for_object" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/expenses/get_claim */
    readExpensesGetClaim: (params: ExpensesGetClaimParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/expenses/get_claim" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/expenses/list_lines */
    readExpensesListLines: (params: ExpensesListLinesParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/expenses/list_lines" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/expenses/list_receipts */
    readExpensesListReceipts: (params: ExpensesListReceiptsParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/expenses/list_receipts" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/expenses/get_profile */
    readExpensesGetProfile: (params: ExpensesGetProfileParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/expenses/get_profile" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/expenses/active_profile */
    readExpensesActiveProfile: (params: ExpensesActiveProfileParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/expenses/active_profile" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/expenses/list_rates */
    readExpensesListRates: (params: ExpensesListRatesParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/expenses/list_rates" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/expenses/get_clearing */
    readExpensesGetClearing: (params: ExpensesGetClearingParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/expenses/get_clearing" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/fx/get_version_by_natural */
    readFxGetVersionByNatural: (params: FxGetVersionByNaturalParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/fx/get_version_by_natural" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/fx/get_version */
    readFxGetVersion: (params: FxGetVersionParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/fx/get_version" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/fx/get_rate_in_version */
    readFxGetRateInVersion: (params: FxGetRateInVersionParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/fx/get_rate_in_version" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/fx/list_rates_in_version */
    readFxListRatesInVersion: (params: FxListRatesInVersionParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/fx/list_rates_in_version" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/fx/list_conversions_for_subject */
    readFxListConversionsForSubject: (params: FxListConversionsForSubjectParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/fx/list_conversions_for_subject" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/fx/get_settle_conversion */
    readFxGetSettleConversion: (params: FxGetSettleConversionParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/fx/get_settle_conversion" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/fx/get_park_conversion */
    readFxGetParkConversion: (params: FxGetParkConversionParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/fx/get_park_conversion" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/fx/get_run */
    readFxGetRun: (params: FxGetRunParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/fx/get_run" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/fx/list_run_lines */
    readFxListRunLines: (params: FxListRunLinesParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/fx/list_run_lines" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/fx/list_ar_items_for_reval */
    readFxListArItemsForReval: (params: FxListArItemsForRevalParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/fx/list_ar_items_for_reval" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/fx/list_ap_items_for_reval */
    readFxListApItemsForReval: (params: FxListApItemsForRevalParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/fx/list_ap_items_for_reval" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/fx/get_stored_rate */
    readFxGetStoredRate: (params: FxGetStoredRateParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/fx/get_stored_rate" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/integrations/load_verified_snapshot */
    readIntegrationsLoadVerifiedSnapshot: (params: IntegrationsLoadVerifiedSnapshotParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/integrations/load_verified_snapshot" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/integrations/get_snapshot */
    readIntegrationsGetSnapshot: (params: IntegrationsGetSnapshotParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/integrations/get_snapshot" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/integrations/get_artifact */
    readIntegrationsGetArtifact: (params: IntegrationsGetArtifactParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/integrations/get_artifact" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/integrations/get_artifact_by_identity */
    readIntegrationsGetArtifactByIdentity: (params: IntegrationsGetArtifactByIdentityParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/integrations/get_artifact_by_identity" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/integrations/get_intent */
    readIntegrationsGetIntent: (params: IntegrationsGetIntentParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/integrations/get_intent" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/integrations/get_intent_by_dedupe */
    readIntegrationsGetIntentByDedupe: (params: IntegrationsGetIntentByDedupeParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/integrations/get_intent_by_dedupe" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/integrations/list_attempts */
    readIntegrationsListAttempts: (params: IntegrationsListAttemptsParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/integrations/list_attempts" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/integrations/get_connection_by_key */
    readIntegrationsGetConnectionByKey: (params: IntegrationsGetConnectionByKeyParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/integrations/get_connection_by_key" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/integrations/get_dispatch_by_intent */
    readIntegrationsGetDispatchByIntent: (params: IntegrationsGetDispatchByIntentParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/integrations/get_dispatch_by_intent" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/integrations/get_dispatch_by_provider_ref */
    readIntegrationsGetDispatchByProviderRef: (params: IntegrationsGetDispatchByProviderRefParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/integrations/get_dispatch_by_provider_ref" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/integrations/get_report */
    readIntegrationsGetReport: (params: IntegrationsGetReportParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/integrations/get_report" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/integrations/get_line_by_ref */
    readIntegrationsGetLineByRef: (params: IntegrationsGetLineByRefParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/integrations/get_line_by_ref" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/inventory/get_warehouse */
    readInventoryGetWarehouse: (params: InventoryGetWarehouseParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/inventory/get_warehouse" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/inventory/get_location */
    readInventoryGetLocation: (params: InventoryGetLocationParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/inventory/get_location" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/inventory/active_costing_policy */
    readInventoryActiveCostingPolicy: (params: InventoryActiveCostingPolicyParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/inventory/active_costing_policy" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/inventory/get_source_document */
    readInventoryGetSourceDocument: (params: InventoryGetSourceDocumentParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/inventory/get_source_document" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/inventory/get_source_line */
    readInventoryGetSourceLine: (params: InventoryGetSourceLineParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/inventory/get_source_line" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/inventory/list_source_lines */
    readInventoryListSourceLines: (params: InventoryListSourceLinesParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/inventory/list_source_lines" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/jobs/list_open */
    readJobsListOpen: (params: JobsListOpenParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/jobs/list_open" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/jobs/report_ambiguous */
    readJobsReportAmbiguous: (params: JobsReportAmbiguousParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/jobs/report_ambiguous" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/payables/get_bill_by_ref */
    readPayablesGetBillByRef: (params: PayablesGetBillByRefParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/payables/get_bill_by_ref" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/payables/get_bill_by_header */
    readPayablesGetBillByHeader: (params: PayablesGetBillByHeaderParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/payables/get_bill_by_header" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/payables/list_bills_by_ref */
    readPayablesListBillsByRef: (params: PayablesListBillsByRefParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/payables/list_bills_by_ref" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/payables/list_duplicate_candidates */
    readPayablesListDuplicateCandidates: (params: PayablesListDuplicateCandidatesParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/payables/list_duplicate_candidates" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/payables/list_bill_events */
    readPayablesListBillEvents: (params: PayablesListBillEventsParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/payables/list_bill_events" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/payables/get_allocation */
    readPayablesGetAllocation: (params: PayablesGetAllocationParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/payables/get_allocation" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/payables/get_reversal_of */
    readPayablesGetReversalOf: (params: PayablesGetReversalOfParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/payables/get_reversal_of" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/payables/list_allocations_for_item */
    readPayablesListAllocationsForItem: (params: PayablesListAllocationsForItemParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/payables/list_allocations_for_item" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/payables/list_allocations_for_settlement */
    readPayablesListAllocationsForSettlement: (params: PayablesListAllocationsForSettlementParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/payables/list_allocations_for_settlement" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/payables/list_item_events */
    readPayablesListItemEvents: (params: PayablesListItemEventsParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/payables/list_item_events" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/payables/get_schedule */
    readPayablesGetSchedule: (params: PayablesGetScheduleParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/payables/get_schedule" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/payables/list_settlements_for_party */
    readPayablesListSettlementsForParty: (params: PayablesListSettlementsForPartyParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/payables/list_settlements_for_party" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/posting/get_journal */
    readPostingGetJournal: (params: PostingGetJournalParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/posting/get_journal" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/posting/journal_lines */
    readPostingJournalLines: (params: PostingJournalLinesParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/posting/journal_lines" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/procurement/tie_out */
    readProcurementTieOut: (params: ProcurementTieOutParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord>("/api/v2/finance/reads/procurement/tie_out" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/projects/get_cost_center */
    readProjectsGetCostCenter: (params: ProjectsGetCostCenterParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/projects/get_cost_center" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/projects/get_cost_center_by_code */
    readProjectsGetCostCenterByCode: (params: ProjectsGetCostCenterByCodeParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/projects/get_cost_center_by_code" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/projects/get_project */
    readProjectsGetProject: (params: ProjectsGetProjectParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/projects/get_project" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/projects/get_budget */
    readProjectsGetBudget: (params: ProjectsGetBudgetParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/projects/get_budget" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/projects/get_budget_event_by_dedupe */
    readProjectsGetBudgetEventByDedupe: (params: ProjectsGetBudgetEventByDedupeParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/projects/get_budget_event_by_dedupe" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/projects/get_commitment */
    readProjectsGetCommitment: (params: ProjectsGetCommitmentParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/projects/get_commitment" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/projects/get_time_entry */
    readProjectsGetTimeEntry: (params: ProjectsGetTimeEntryParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/projects/get_time_entry" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/projects/get_cost_entry_by_dedupe */
    readProjectsGetCostEntryByDedupe: (params: ProjectsGetCostEntryByDedupeParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/projects/get_cost_entry_by_dedupe" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/projects/get_cost_entry */
    readProjectsGetCostEntry: (params: ProjectsGetCostEntryParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/projects/get_cost_entry" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/projects/get_rate_profile */
    readProjectsGetRateProfile: (params: ProjectsGetRateProfileParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/projects/get_rate_profile" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/projects/get_rate_version */
    readProjectsGetRateVersion: (params: ProjectsGetRateVersionParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/projects/get_rate_version" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/projects/get_milestone */
    readProjectsGetMilestone: (params: ProjectsGetMilestoneParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/projects/get_milestone" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/projects/get_template */
    readProjectsGetTemplate: (params: ProjectsGetTemplateParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/projects/get_template" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/projects/get_occurrence */
    readProjectsGetOccurrence: (params: ProjectsGetOccurrenceParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/projects/get_occurrence" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/projects/get_occurrence_by_key */
    readProjectsGetOccurrenceByKey: (params: ProjectsGetOccurrenceByKeyParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/projects/get_occurrence_by_key" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/projects/get_wip_policy */
    readProjectsGetWipPolicy: (params: ProjectsGetWipPolicyParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/projects/get_wip_policy" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/projects/get_wip_evaluation */
    readProjectsGetWipEvaluation: (params: ProjectsGetWipEvaluationParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/projects/get_wip_evaluation" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/projects/get_wip_evaluation_at */
    readProjectsGetWipEvaluationAt: (params: ProjectsGetWipEvaluationAtParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/projects/get_wip_evaluation_at" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/projects/get_driver */
    readProjectsGetDriver: (params: ProjectsGetDriverParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/projects/get_driver" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/projects/get_allocation */
    readProjectsGetAllocation: (params: ProjectsGetAllocationParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/projects/get_allocation" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/receivables/get_settlement_by_ref */
    readReceivablesGetSettlementByRef: (params: ReceivablesGetSettlementByRefParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/receivables/get_settlement_by_ref" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/receivables/get_allocation */
    readReceivablesGetAllocation: (params: ReceivablesGetAllocationParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/receivables/get_allocation" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/receivables/get_reversal_of */
    readReceivablesGetReversalOf: (params: ReceivablesGetReversalOfParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/receivables/get_reversal_of" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/receivables/list_allocations_for_item */
    readReceivablesListAllocationsForItem: (params: ReceivablesListAllocationsForItemParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/receivables/list_allocations_for_item" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/receivables/list_allocations_for_settlement */
    readReceivablesListAllocationsForSettlement: (params: ReceivablesListAllocationsForSettlementParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/receivables/list_allocations_for_settlement" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/receivables/list_item_events */
    readReceivablesListItemEvents: (params: ReceivablesListItemEventsParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/receivables/list_item_events" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/receivables/get_conversion_by_quote */
    readReceivablesGetConversionByQuote: (params: ReceivablesGetConversionByQuoteParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/receivables/get_conversion_by_quote" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/receivables/get_schedule */
    readReceivablesGetSchedule: (params: ReceivablesGetScheduleParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/receivables/get_schedule" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/reconciliation/fetch_session */
    readReconciliationFetchSession: (params: ReconciliationFetchSessionParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/reconciliation/fetch_session" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/reconciliation/fetch_session_line */
    readReconciliationFetchSessionLine: (params: ReconciliationFetchSessionLineParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/reconciliation/fetch_session_line" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/reconciliation/fetch_session_lines */
    readReconciliationFetchSessionLines: (params: ReconciliationFetchSessionLinesParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/reconciliation/fetch_session_lines" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/reconciliation/fetch_bank_line */
    readReconciliationFetchBankLine: (params: ReconciliationFetchBankLineParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/reconciliation/fetch_bank_line" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/reconciliation/fetch_match */
    readReconciliationFetchMatch: (params: ReconciliationFetchMatchParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/reconciliation/fetch_match" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/reconciliation/match_left_lines */
    readReconciliationMatchLeftLines: (params: ReconciliationMatchLeftLinesParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/reconciliation/match_left_lines" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/reconciliation/fetch_adjustment */
    readReconciliationFetchAdjustment: (params: ReconciliationFetchAdjustmentParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/reconciliation/fetch_adjustment" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/reconciliation/fetch_adjustment_by_key */
    readReconciliationFetchAdjustmentByKey: (params: ReconciliationFetchAdjustmentByKeyParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/reconciliation/fetch_adjustment_by_key" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/reconciliation/match_events */
    readReconciliationMatchEvents: (params: ReconciliationMatchEventsParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/reconciliation/match_events" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/revenue/get_contract */
    readRevenueGetContract: (params: RevenueGetContractParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/revenue/get_contract" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/revenue/current_version */
    readRevenueCurrentVersion: (params: RevenueCurrentVersionParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/revenue/current_version" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/revenue/get_version */
    readRevenueGetVersion: (params: RevenueGetVersionParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/revenue/get_version" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/settlements/get_payment_by_settlement */
    readSettlementsGetPaymentBySettlement: (params: SettlementsGetPaymentBySettlementParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/settlements/get_payment_by_settlement" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/settlements/get_source_event */
    readSettlementsGetSourceEvent: (params: SettlementsGetSourceEventParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/settlements/get_source_event" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/treasury/get_assumption */
    readTreasuryGetAssumption: (params: TreasuryGetAssumptionParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/treasury/get_assumption" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/treasury/get_forecast_run */
    readTreasuryGetForecastRun: (params: TreasuryGetForecastRunParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/treasury/get_forecast_run" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/treasury/list_forecast_lines */
    readTreasuryListForecastLines: (params: TreasuryListForecastLinesParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/treasury/list_forecast_lines" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/workflow/active_set */
    readWorkflowActiveSet: (params: WorkflowActiveSetParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/workflow/active_set" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/workflow/get_set */
    readWorkflowGetSet: (params: WorkflowGetSetParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/workflow/get_set" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/workflow/get_decision */
    readWorkflowGetDecision: (params: WorkflowGetDecisionParams = {}, options: CallOptions = {}) =>
      requestJson<JsonRecord | null>("/api/v2/finance/reads/workflow/get_decision" + qs(params as unknown as JsonRecord), {}, options),
    /** GET /api/v2/finance/reads/workflow/list_decisions */
    readWorkflowListDecisions: (params: WorkflowListDecisionsParams = {}, options: CallOptions = {}) =>
      requestJson<Paged<JsonRecord>>("/api/v2/finance/reads/workflow/list_decisions" + qs(params as unknown as JsonRecord), {}, options),
  },
};
export interface NewAutomation {
  name: string;
  profile_id: string;
  worker_principal_id: UuidString;
  book_id: UuidString | null;
  schedule_kind: "then";
  schedule: JsonValue;
  action_kind: "tool_read" | "none";
  action: JsonValue;
  approval_mode: "required" | "none";
  max_runs: number;
}
export interface NewEvalCase {
  case_key: string;
  kind: "qa" | "adversarial" | "unsupported" | "evidence";
  spec: JsonValue;
}
export interface NewEvalDataset {
  name: string;
  provenance: "synthetic_approved" | "anonymized_approved";
  fixture_hash: string;
  approved_by_kind: string;
  approved_by_id: string;
  notes: string | null;
  cases: NewEvalCase[];
}
export interface NewEvalRun {
  dataset_id: UuidString;
  profile_id: string | null;
  provider: string;
  model: string;
  max_cost_micros: number;
  max_tokens: number;
  max_cases: number;
}
export interface MemorySource {
  target_kind: "command_receipt" | "media_object" | "evidence_object";
  target_id: UuidString;
  effect_index: number | null;
}
export interface NewMemoryNote {
  scope: string;
  summary: string;
  sources: MemorySource[];
  supersedes: UuidString | null;
  received_at: string /* RFC3339 */ | null;
}
export interface CapitalizeSpec {
  asset_id: UuidString;
  accounting_date: string /* YYYY-MM-DD */;
  clearing_account: string;
  rate_version_id: UuidString | null;
  correlation_id: string | null;
  causation_id: string | null;
}
export interface DisposeSpec {
  asset_id: UuidString;
  disposal_date: string /* YYYY-MM-DD */;
  proceeds: string;
  proceeds_account: string;
  gain_loss_account: string;
  approval_id: UuidString;
  rate_version_id: UuidString | null;
  correlation_id: string | null;
  causation_id: string | null;
}
export interface ImpairSpec {
  asset_id: UuidString;
  amount: string;
  accounting_date: string /* YYYY-MM-DD */;
  loss_account: string;
  approval_id: UuidString;
  rate_version_id: UuidString | null;
  reason: string;
  correlation_id: string | null;
  causation_id: string | null;
}
export interface ComponentSpec {
  code: string;
  description: string;
  cost: string;
  residual_value: string;
  useful_life_months: number;
}
export interface AssetRegisterSpec {
  code: string;
  description: string;
  asset_class: string;
  acquisition_source_kind: string;
  acquisition_source_id: string;
  acquisition_date: string /* YYYY-MM-DD */;
  capitalization_date: string /* YYYY-MM-DD */;
  location: string;
  custodian: string;
  cost: string;
  residual_value: string;
  currency: string;
  useful_life_months: number;
  method: string;
  asset_account: string;
  expense_account: string;
  acc_dep_account: string;
  components: ComponentSpec[];
  correlation_id: string | null;
  causation_id: string | null;
}
export interface DeferralSpec {
  kind: string;
  code: string;
  description: string;
  source_kind: string;
  source_id: string;
  total_amount: string;
  currency: string;
  start_date: string /* YYYY-MM-DD */;
  period_months: number;
  allocation_basis: string;
  balance_account: string;
  expense_account: string;
  correlation_id: string | null;
  causation_id: string | null;
}
export interface SettleSpec {
  deferral_id: UuidString;
  accounting_date: string /* YYYY-MM-DD */;
  contra_account: string;
  approval_id: UuidString;
  rate_version_id: UuidString | null;
  reason: string;
  correlation_id: string | null;
  causation_id: string | null;
}
export interface LeaseActivateSpec {
  lease_id: UuidString;
}
export interface LeaseProfileSpec {
  code: string;
  adapter: string;
  capabilities: JsonValue;
  description: string;
}
export interface LeaseProfileEnableSpec {
  profile_id: UuidString;
  review_evidence_ref: string;
  review_digest: string;
  approval_id: UuidString;
}
export interface LeaseSpec {
  code: string;
  description: string;
  lessor: string;
  contract_ref: string;
  commencement_date: string /* YYYY-MM-DD */;
  term_months: number;
  payment_amount: string;
  payment_frequency_months: number;
  discount_rate: string;
  currency: string;
  features: JsonValue;
  profile_id: UuidString | null;
  expense_account: string;
  liability_account: string;
  correlation_id: string | null;
  causation_id: string | null;
}
export interface OccurrencePostSpec {
  occurrence_id: UuidString;
  rate_version_id: UuidString | null;
  correlation_id: string | null;
  causation_id: string | null;
}
export interface PostDueSpec {
  schedule_id: UuidString;
  through_date: string /* YYYY-MM-DD */;
  rate_version_id: UuidString | null;
  correlation_id: string | null;
  causation_id: string | null;
}
export interface ReviseSpec {
  schedule_id: UuidString;
  approval_id: UuidString;
  residual_value: string | null;
  remaining_months: number | null;
  total_amount: string | null;
  debit_account: string | null;
  credit_account: string | null;
  effective_from: string /* YYYY-MM-DD */;
  reason: string;
  correlation_id: string | null;
  causation_id: string | null;
}
export interface BankAccountSpec {
  account_key: string;
  display_name: string;
  institution: string | null;
  currency: string;
  external_ref_masked: string;
  connector: "csv" | "ofx" | "qfx" | "manual";
  posting_role: "ledger" | "clearing";
  ledger_account_id: UuidString | null;
  clearing_account_id: UuidString | null;
  party_id: UuidString | null;
}
export interface BankAccountUpdateSpec {
  bank_account_id: UuidString;
  expected_version: number;
  display_name: string | null;
  institution: string | null;
  ledger_account_id: UuidString | null;
  clearing_account_id: UuidString | null;
  party_id: UuidString | null;
  status: "active" | "closed" | null;
}
export interface ImportStageSpec {
  bank_account_id: UuidString;
  source_kind: "csv" | "ofx" | "qfx";
  source_name: string;
  content: number[];
  parser_name: string;
  parser_version: number;
  mapping: JsonValue;
}
export interface TypesAdjustmentSpec {
  item_id: UuidString;
  warehouse_id: UuidString;
  location_id: UuidString | null;
  kind: "qty" | "value" | "qty_and_value";
  qty_delta: MoneyString | null;
  value_delta: MoneyString | null;
  offset_account_number: string;
  accounting_date: string /* YYYY-MM-DD */;
  book_id: UuidString;
  source_document_id: UuidString | null;
  source_movement_id: UuidString | null;
  expected_balance_version: number | null;
  reason: string | null;
}
export interface TypesSourceLine {
  account_number: string;
  debit: string;
  credit: string;
  dimension_set_id: UuidString | null;
}
export interface BatchSpec {
  source_kind: string;
  source_id: string;
  accounting_date: string /* YYYY-MM-DD */;
  description: string;
  source_currency: string;
  source_lines: TypesSourceLine[];
  treatment_map_id: UuidString | null;
  rate_version_id: UuidString | null;
  adjustment_lines: Record<string, TypesSourceLine[]>;
  correlation_id: string | null;
  causation_id: string | null;
}
export interface InitializeSpec {
  book_id: UuidString;
  procedure: string;
  procedure_version: string;
  source_ref: string;
  opening_date: string /* YYYY-MM-DD */;
  opening_lines: TypesSourceLine[];
  approval_id: UuidString;
  correlation_id: string | null;
  causation_id: string | null;
}
export interface MapActivateSpec {
  treatment_map_id: UuidString;
}
export interface TreatmentRuleSpec {
  book_id: UuidString;
  ordinal: number;
  treatment: string;
  account_map: Record<string, string>;
}
export interface TreatmentMapSpec {
  source_kind: string;
  version: number;
  name: string;
  description: string;
  rules: TreatmentRuleSpec[];
}
export interface SecondaryBookSpec {
  code: string;
  name: string;
  currency: string;
  policy_version: string;
}
export interface CheckSpec {
  check_key: string;
  kind: "ar_ap_control_tie_out" | "bank_reconciliation" | "inventory_gl_tie_out" | "suspense_review" | "scheduled_postings" | "intercompany_balance" | "control_findings" | "open_work_items";
  level: "hard" | "soft";
  params: JsonValue;
  evidence_required: boolean;
  waivable: boolean;
}
export interface DefinitionCreateSpec {
  code: string;
  name: string;
  owner: string;
  required_signoffs: number;
  exception_policy: JsonValue;
  checks: CheckSpec[];
  activate: boolean;
}
export interface DefinitionReviseSpec {
  definition_id: UuidString;
  expected_version: number;
  checks: CheckSpec[];
  name: string | null;
  owner: string | null;
  required_signoffs: number | null;
  exception_policy: JsonValue | null;
}
export interface AccountRoleSpec {
  book_id: UuidString;
  account_role: "ar_control" | "ap_control" | "customer_advance" | "vendor_advance" | "revenue_default" | "expense_default" | "tax_payable" | "tax_receivable" | "bank_fees" | "suspense";
  account_id: UuidString;
  currency: string | null;
  priority: number | null;
}
export interface BeneficiarySpec {
  party_id: UuidString;
  label: string;
  currency: string;
  account_display: string;
  secret_ref: string;
  evidence_id: UuidString | null;
}
export interface BeneficiaryRevisionSpec {
  beneficiary_id: UuidString;
  expected_revision: number;
  label: string | null;
  currency: string | null;
  account_display: string | null;
  secret_ref: string | null;
  status: "active" | "retired" | null;
  reason: string | null;
  evidence_id: UuidString | null;
}
export interface UomInput {
  code: string;
  label: string;
  dimension: "count" | "mass" | "time" | "volume" | "length" | "other";
  base_ratio: string | null;
}
export interface PriceInput {
  price_list: string;
  currency: string;
  unit_price: string;
  valid_from: string;
  valid_to: string | null;
}
export interface CatalogItemSpec {
  sku: string;
  label: string;
  description: string;
  item_kind: "good" | "service";
  uom: UomInput | null;
  price: PriceInput | null;
}
export interface ContactMapSpec {
  legacy_contact_id: UuidString;
  party_id: UuidString;
}
export interface ImportSpec {
  limit: number;
}
export interface DraftLineSpec {
  catalog_item_id: UuidString | null;
  description: string;
  quantity: string;
  unit_price: string;
  uom_code: string | null;
  discount_percent: string | null;
  tax_code: string | null;
  tax_mode: JsonRecord | null;
  account_id: UuidString | null;
  dimension_set_id: UuidString | null;
  source_line_ref: string | null;
  /** An explicit "no tax" (`tax_code` stays null); omit for automatic. */
  tax_choice?: "NO_TAX" | null;
  /** Why the line's tax differs from what determination chose: 1 to 500 characters. */
  tax_reason?: string | null;
}
/** A draft's place-of-supply override: India's two-digit GST state code or
 * `export`, with a required reason. The value `auto` on an update removes an
 * earlier override. */
export interface PlaceOfSupplyOverride {
  value: string;
  reason?: string | null;
}
export interface CancelReplaceSpec {
  original_document_id: UuidString;
  expected_original_version: number;
  void_reason: string;
  accounting_date: string /* YYYY-MM-DD */;
  book_id: UuidString | null;
  lines: DraftLineSpec[] | null;
  memo: string | null;
  due_date: string /* YYYY-MM-DD */ | null;
  approval_id: UuidString | null;
}
export interface CorrectSpec {
  original_header_id: UuidString | null;
  expected_original_version: number | null;
  series_id: UuidString | null;
  reason: string | null;
  accounting_date: string /* YYYY-MM-DD */;
  issue_date: string /* YYYY-MM-DD */ | null;
  lines: DraftLineSpec[] | null;
  party_id: UuidString | null;
  book_id: UuidString | null;
  currency: string | null;
  correction_kind: "invoice" | "bill" | "quote" | "credit_note" | "debit_note" | null;
  memo: string | null;
  source_channel: string | null;
  doc_discount_percent: string | null;
  doc_discount_amount: string | null;
  approval_id: UuidString | null;
}
export interface DiscardSpec {
  header_id: UuidString;
  expected_version: number;
}
export interface DraftSpec {
  kind: "invoice" | "bill" | "quote" | "credit_note" | "debit_note";
  party_id: UuidString;
  book_id: UuidString;
  series_id: UuidString | null;
  currency: string;
  payment_terms_id: UuidString | null;
  due_date: string /* YYYY-MM-DD */ | null;
  original_header_id: UuidString | null;
  independent_credit_reason: string | null;
  doc_discount_percent: string | null;
  doc_discount_amount: string | null;
  memo: string;
  source_channel: string;
  lines: DraftLineSpec[];
  /** The date the draft's tax is worked out for; today when omitted. */
  tax_date?: string /* YYYY-MM-DD */ | null;
  place_of_supply?: PlaceOfSupplyOverride | null;
}
export interface FulfillLineSpec {
  line_id: UuidString;
  qty: MoneyString;
}
export interface FulfillSpec {
  header_id: UuidString;
  expected_fulfillment_version: number;
  state: "not_started" | "partial" | "fulfilled" | "cancelled";
  quantity_fulfilled: MoneyString;
  lines?: FulfillLineSpec[];
  warehouse_id?: UuidString | null;
  location_id?: UuidString | null;
  delivery_date?: string /* YYYY-MM-DD */ | null;
  book_id?: UuidString | null;
}
export interface DocumentsIssueSpec {
  header_id: UuidString;
  expected_version: number;
  series_id: UuidString | null;
  book_id: UuidString | null;
  accounting_date: string /* YYYY-MM-DD */;
  issue_date: string /* YYYY-MM-DD */ | null;
  approval_id: UuidString | null;
  rate_version_id: UuidString | null;
}
export interface UpdateDraftSpec {
  header_id: UuidString;
  expected_version: number;
  party_id: UuidString | null;
  series_id: UuidString | null;
  currency: string | null;
  payment_terms_id: JsonRecord | null;
  due_date: JsonRecord | null;
  independent_credit_reason: JsonRecord | null;
  doc_discount_percent: JsonRecord | null;
  doc_discount_amount: JsonRecord | null;
  memo: string | null;
  lines: DraftLineSpec[] | null;
  tax_date?: string /* YYYY-MM-DD */ | null;
  place_of_supply?: PlaceOfSupplyOverride | null;
}
export interface DocumentsVoidSpec {
  header_id: UuidString;
  expected_version: number;
  reason: string;
  accounting_date: string /* YYYY-MM-DD */;
  book_id: UuidString | null;
  approval_id: UuidString | null;
}
export interface SeriesUpsertSpec {
  kind: "invoice" | "bill" | "quote" | "credit_note" | "debit_note";
  code: string;
  label: string;
  prefix: string;
  fiscal_profile: "strict" | "relaxed";
  numbering_scope: "continuous" | "per_fiscal_year";
  next_number_start: number;
  requires_approval: boolean;
  is_active: boolean;
}
export interface AddressInput {
  address_key: string;
  address_kind: "registered" | "billing" | "shipping" | "remit_to" | "other";
  line1: string;
  line2: string | null;
  city: string | null;
  region: string | null;
  postal_code: string | null;
  country_code: string;
  is_primary: boolean;
}
export interface ChannelInput {
  channel_key: string;
  channel: "email" | "phone" | "other";
  channel_value: string;
  is_primary: boolean;
}
export interface TaxIdentityInput {
  jurisdiction: string;
  identity_type: string;
  identity_value: string;
  valid_from: string | null;
  valid_to: string | null;
}
export interface PartyCreateSpec {
  display_name: string;
  party_kind: "organization" | "person";
  external_ref: string | null;
  notes: string;
  roles: "customer" | "vendor" | "payee"[];
  addresses: AddressInput[];
  channels: ChannelInput[];
  tax_identities: TaxIdentityInput[];
}
export interface PartyUpdateSpec {
  party_id: UuidString;
  expected_version: number;
  display_name: string | null;
  status: "active" | "inactive" | null;
  notes: string | null;
  open_roles: "customer" | "vendor" | "payee"[];
  close_roles: "customer" | "vendor" | "payee"[];
  addresses: AddressInput[];
  channels: ChannelInput[];
  tax_identities: TaxIdentityInput[];
}
export interface TermsSpec {
  code: string;
  label: string;
  due_days: number;
  discount_percent: string | null;
  discount_days: number | null;
}
export interface EliminationRuleCreateSpec {
  cons_group_id: UuidString;
  due_to_group_account: string;
  due_from_group_account: string;
}
export interface GroupCreateSpec {
  code: string;
  name: string;
  reporting_currency: string;
  rate_version_id: UuidString | null;
  rounding_account: string | null;
}
export interface MappingPutSpec {
  cons_group_id: UuidString;
  source_entity_id: UuidString;
  source_account_number: string;
  group_account_number: string;
}
export interface MemberAddSpec {
  cons_group_id: UuidString;
  source_entity_id: UuidString;
  source_book_id: UuidString;
  ownership_pct: MoneyString;
  effective_from: string /* YYYY-MM-DD */;
  effective_to: string /* YYYY-MM-DD */ | null;
  included: boolean;
}
export interface MemberUpdateSpec {
  member_id: UuidString;
  included: boolean | null;
  effective_from: string /* YYYY-MM-DD */ | null;
  effective_to: JsonRecord | null;
}
export interface RunExecuteSpec {
  cons_group_id: UuidString;
  cutoff_date: string /* YYYY-MM-DD */;
}
export interface AcknowledgeSpec {
  finding_id: UuidString;
  note: string | null;
  snooze_secs: number;
}
export interface TypesRegisterSpec {
  header_id: UuidString;
  vendor_reference: string;
  vendor_invoice_date: string /* YYYY-MM-DD */;
  evidence_id: UuidString | null;
  beneficiary_id: UuidString | null;
  allow_ref_collision: boolean;
}
export interface EvaluateSpec {
  control_key: string | null;
  evaluated_at: string /* RFC3339 */ | null;
}
export interface PaymentTarget {
  open_item_id: UuidString;
  amount: MoneyString;
}
export interface CreditApplySpec {
  source: string;
  book_id: UuidString;
  targets: PaymentTarget[];
}
export interface CreditUnwindSpec {
  source: string;
  book_id: UuidString;
  accounting_date: string /* YYYY-MM-DD */;
  reason: string | null;
}
export interface PaymentCorrectSpec {
  original_payment_id: UuidString;
  book_id: UuidString;
  accounting_date: string /* YYYY-MM-DD */;
  reason: string;
  evidence_id: UuidString | null;
  corrected_source_ref: string;
  corrected_amount: MoneyString;
  corrected_party_id: UuidString;
  corrected_funding_account_id: UuidString;
  corrected_channel: "manual" | "api" | "bank_import" | "provider" | "edi" | "portal" | "sandbox";
  corrected_targets: PaymentTarget[];
  corrected_beneficiary_id: UuidString | null;
}
export interface PaymentReverseSpec {
  payment_id: UuidString;
  book_id: UuidString;
  accounting_date: string /* YYYY-MM-DD */;
  reason: string | null;
  evidence_id: UuidString | null;
}
export interface ProviderSource {
  provider: string;
  source_event_id: string;
}
export interface RefundApplySpec {
  original_payment_id: UuidString;
  book_id: UuidString;
  source_ref: string;
  amount: MoneyString;
  accounting_date: string /* YYYY-MM-DD */;
  evidence_id: UuidString | null;
  provider_source: ProviderSource | null;
  reason: string | null;
  chargeback: boolean;
  clawback_allocations: UuidString[];
}
export interface DocumentDeliveryDispatchSpec {
  header_id: UuidString;
  channel: "email";
  recipient_channel_id: UuidString | null;
  locale: string | null;
  purpose: string | null;
}
export interface RequeueSpec {
  intent_id: UuidString;
}
export interface AppendVersionInput {
  evidence_id: UuidString;
  content_checksum: string;
  size_bytes: number | null;
  media_object_id: UuidString | null;
  parser_name: string | null;
  parser_version: string | null;
  detail: JsonValue;
}
export interface LinkInput {
  evidence_id: UuidString;
  link_kind: "acquisition" | "occurrence" | "impairment" | "disposal" | "settlement";
  target_kind: "command_receipt" | "media_object" | "evidence_object";
  target_id: UuidString;
  effect_index: number | null;
  detail: JsonValue;
}
export interface RedactInput {
  evidence_id: UuidString;
  reason: string;
  expected_version: number;
}
export interface RecordDocumentInput {
  document_type: string;
  origin_channel: "api" | "web" | "email" | "batch_import" | "async";
  received_at: string /* RFC3339 */ | null;
  retention_class: "standard" | "accounting" | "transient";
  book_id: UuidString | null;
  source_media_object_id: UuidString | null;
  source_bucket: string;
  source_object_key: string;
  checksum_sha256: string;
  encryption_status: "unknown" | "encrypted" | "unencrypted";
  detail: JsonValue;
  size_bytes: number | null;
  version_media_object_id: UuidString | null;
}
export interface SetHoldInput {
  evidence_id: UuidString;
  legal_hold: boolean;
  expected_version: number;
}
export interface VerifyLinkInput {
  link_id: UuidString;
}
export interface CardClearSpec {
  clearing_id: UuidString;
}
export interface TypesCancelSpec {
  bill_id: UuidString;
  reason: string;
}
export interface TypesDecideSpec {
  bill_id: UuidString;
  decision: string;
  reason: string | null;
}
export interface TypesPostSpec {
  bill_id: UuidString;
  header_id: UuidString;
  book_id: UuidString;
  accounting_date: string /* YYYY-MM-DD */;
  expected_version: number;
}
export interface TypesResolveDuplicateSpec {
  bill_id: UuidString;
  decision: string;
  reason: string | null;
}
export interface TypesSubmitSpec {
  bill_id: UuidString;
  accounting_date: string /* YYYY-MM-DD */;
}
export interface SyncSpec {
  claim_id: UuidString;
}
export interface PolicyActivateSpec {
  profile_id: UuidString;
}
export interface PolicyRateSpec {
  rate_kind: "mileage" | "per_diem";
  category: string | null;
  currency: string;
  rate: string;
  unit: string;
  effective_from: string /* YYYY-MM-DD */;
  effective_to: string /* YYYY-MM-DD */ | null;
}
export interface PolicyUpsertSpec {
  name: string;
  description: string | null;
  rates: PolicyRateSpec[];
  activate: boolean;
}
export interface ConfigRowSpec {
  row_key: string;
  row_kind: "tax_rate" | "return_form" | "numbering" | "payment_file" | "reporting_map";
  jurisdiction: string;
  effective_from: string /* YYYY-MM-DD */;
  effective_to: string /* YYYY-MM-DD */ | null;
  payload: JsonValue;
  source_ref: string;
  reviewed_version: string | null;
}
export interface AppendConfigSpec {
  pack_id: string;
  pack_version: string;
  rows: ConfigRowSpec[];
}
export interface ConfigRowRef {
  row_key: string;
  effective_from: string /* YYYY-MM-DD */;
}
export interface ReviewConfigSpec {
  pack_id: string;
  pack_version: string;
  rows: ConfigRowRef[];
  reviewed_version: string;
}
export interface ProviderReviewSpec {
  jurisdiction: string;
  accepted: boolean;
  reviewer_version: string;
  detail: string | null;
}
export interface TypesActivateSpec {
  pack_id: string;
  pack_version: string;
  scope: "sandbox" | "production";
  as_of: string /* YYYY-MM-DD */;
  reviewed_version: string;
  evidence_ref: string | null;
  provider_review: ProviderReviewSpec | null;
}
export interface SuspendSpec {
  pack_id: string;
  pack_version: string;
  reason: string;
}
export interface RecordExtractionInput {
  evidence_version_id: UuidString;
  parser_name: string;
  parser_version: string;
  model_name: string | null;
  model_version: string | null;
  status: "completed" | "partial" | "failed";
  extracted_fields: JsonValue;
  field_confidences: JsonValue;
  source_refs: JsonValue;
  warnings: JsonValue;
}
export interface ReviewExtractionInput {
  run_id: UuidString;
  decision: "confirmed" | "corrected" | "rejected";
  corrected_fields: JsonValue | null;
}
export interface FxReverseSpec {
  allocation_id: UuidString;
  book_id: UuidString;
  accounting_date: string /* YYYY-MM-DD */;
}
export interface FxRecordSpec {
  source_ref: string;
  amount: MoneyString;
  currency: string;
  party_id: UuidString;
  book_id: UuidString;
  funding_account_id: UuidString;
  accounting_date: string /* YYYY-MM-DD */;
  channel: "manual" | "api" | "bank_import" | "provider" | "edi" | "portal" | "sandbox";
  evidence_id: UuidString | null;
  provider_source: ProviderSource | null;
  beneficiary_id: UuidString | null;
  rate_version_id: UuidString | null;
  targets: PaymentTarget[];
}
export interface ManualRateSpec {
  version_label: string;
  base_currency: string;
  quote_currency: string;
  rate: MoneyString;
  effective_date: string /* YYYY-MM-DD */;
  note: string;
}
export interface RateLine {
  base_currency: string;
  quote_currency: string;
  rate: MoneyString;
  value_date: string /* YYYY-MM-DD */;
}
export interface RatePublishSpec {
  source_name: string;
  version_label: string;
  effective_date: string /* YYYY-MM-DD */;
  lines: RateLine[];
  note: string | null;
}
export interface ReversalSpec {
  revaluation_id: UuidString;
  book_id: UuidString;
  accounting_date: string /* YYYY-MM-DD */;
  reason: string;
}
export interface RevaluationSpec {
  book_id: UuidString;
  as_of_date: string /* YYYY-MM-DD */;
  policy_version: string;
  rate_version_id: UuidString | null;
}
export interface FxUnappliedSpec {
  payment_id: UuidString;
  book_id: UuidString;
  expected_version: number | null;
  targets: PaymentTarget[];
  accounting_date: string /* YYYY-MM-DD */;
}
export interface TypesPrepareSpec {
  party_id: UuidString;
  book_id: UuidString;
  targets: PaymentTarget[];
  beneficiary_id: UuidString;
  funding_account_id: UuidString;
  value_date: string /* YYYY-MM-DD */;
  connector: "live" | "sandbox";
  ttl_secs: number | null;
}
export interface CostingPolicySetSpec {
  book_id: UuidString;
  method: string | null;
  effective_from: string /* YYYY-MM-DD */;
}
export interface UomConversionSpec {
  uom: string;
  per_base: MoneyString;
}
export interface ItemCreateSpec {
  sku: string;
  name: string;
  base_uom: string;
  inventory_account_id: UuidString;
  cogs_account_id: UuidString;
  adjustment_account_id: UuidString;
  stock_policy: string | null;
  uom_conversions: UomConversionSpec[];
}
export interface ItemUpdateSpec {
  item_id: UuidString;
  name: string | null;
  inventory_account_id: UuidString | null;
  cogs_account_id: UuidString | null;
  adjustment_account_id: UuidString | null;
  active: boolean | null;
  uom_conversions: UomConversionSpec[];
}
export interface LocationCreateSpec {
  warehouse_id: UuidString;
  code: string;
  is_default: boolean | null;
}
export interface ReceiptSpec {
  item_id: UuidString;
  warehouse_id: UuidString;
  location_id: UuidString | null;
  qty: MoneyString;
  uom: string | null;
  unit_cost: MoneyString;
  offset_account_number: string;
  accounting_date: string /* YYYY-MM-DD */;
  book_id: UuidString;
  source_document_id: UuidString | null;
  source_line_id: UuidString | null;
  is_return: boolean;
}
export interface ReleaseReservationSpec {
  reservation_id: UuidString;
  qty: MoneyString | null;
}
export interface ReserveSpec {
  item_id: UuidString;
  warehouse_id: UuidString;
  location_id: UuidString | null;
  qty: MoneyString;
  uom: string | null;
  source_document_id: UuidString | null;
  expires_on: string /* YYYY-MM-DD */ | null;
}
export interface SourceDocumentLineSpec {
  item_id: UuidString;
  qty: MoneyString;
  uom: string | null;
  unit_cost: MoneyString | null;
}
export interface SourceDocumentRegisterSpec {
  kind: "purchase_receipt" | "sale_order" | "customer_return" | "vendor_return" | "transfer" | "adjustment" | "manual";
  external_ref: string | null;
  party_id: UuidString | null;
  header_id: UuidString | null;
  lines: SourceDocumentLineSpec[];
}
export interface TransferCancelSpec {
  transfer_id: UuidString;
  cancel_date: string /* YYYY-MM-DD */;
}
export interface TransferDispatchSpec {
  item_id: UuidString;
  from_warehouse_id: UuidString;
  from_location_id: UuidString | null;
  to_warehouse_id: UuidString;
  to_location_id: UuidString | null;
  qty: MoneyString;
  uom: string | null;
  book_id: UuidString;
  dispatch_date: string /* YYYY-MM-DD */;
  source_document_id: UuidString | null;
}
export interface TransferReceiveSpec {
  transfer_id: UuidString;
  qty: MoneyString | null;
  receive_date: string /* YYYY-MM-DD */;
}
export interface WarehouseCreateSpec {
  code: string;
  name: string;
}
export interface NewMigrationOperation {
  migration_key: string;
  batch_size: number;
}
export interface TypesApplyTarget {
  open_item_id: UuidString;
  amount: MoneyString;
}
export interface TypesApplySpec {
  source: string;
  targets: TypesApplyTarget[];
}
export interface TypesReverseSpec {
  allocation_id: UuidString;
  book_id: UuidString;
  accounting_date: string /* YYYY-MM-DD */;
}
export interface TypesCloseSpec {
  open_item_id: UuidString;
  reason: string;
}
export interface HoldSpec {
  open_item_id: UuidString;
  reason: string;
  due_at: string /* RFC3339 */ | null;
}
export interface TypesMaterializeSpec {
  header_id: UuidString;
}
export interface ReleaseHoldSpec {
  open_item_id: UuidString;
  resolution: string;
}
export interface TypesWriteOffSpec {
  open_item_id: UuidString;
  book_id: UuidString;
  accounting_date: string /* YYYY-MM-DD */;
  reason: string;
}
export interface ApproveSpec {
  intent_id: UuidString;
  decision: string;
  reason: string | null;
}
export interface ChargebackSpec {
  original_payment_id: UuidString;
  book_id: UuidString;
  source_ref: string;
  amount: MoneyString;
  accounting_date: string /* YYYY-MM-DD */;
  evidence_id: UuidString | null;
  reason: string | null;
}
export interface RecordSpec {
  source_ref: string;
  amount: MoneyString;
  currency: string;
  party_id: UuidString;
  book_id: UuidString;
  funding_account_id: UuidString;
  accounting_date: string /* YYYY-MM-DD */;
  channel: "manual" | "api" | "bank_import" | "provider" | "edi" | "portal" | "sandbox";
  evidence_id: UuidString | null;
  provider_source: ProviderSource | null;
  beneficiary_id: UuidString | null;
  targets: PaymentTarget[];
}
export interface RefundSpec {
  original_payment_id: UuidString;
  book_id: UuidString;
  source_ref: string;
  amount: MoneyString;
  accounting_date: string /* YYYY-MM-DD */;
  evidence_id: UuidString | null;
  reason: string | null;
}
export interface ReleaseSpec {
  intent_id: UuidString;
  book_id: UuidString;
  accounting_date: string /* YYYY-MM-DD */;
}
export interface UnappliedApplySpec {
  payment_id: UuidString;
  book_id: UuidString;
  expected_version: number | null;
  targets: PaymentTarget[];
  accounting_date: string /* YYYY-MM-DD */;
}
export interface BudgetCloseSpec {
  budget_id: UuidString;
}
export interface TypesBudgetCreateSpec {
  name: string;
  book_id: UuidString | null;
  currency: string;
  enforcement: string;
  period_start: string /* YYYY-MM-DD */;
  period_end: string /* YYYY-MM-DD */;
  limit_amount: MoneyString;
}
export interface ReceiptAllocSpec {
  receipt_line_id: UuidString;
  qty: MoneyString;
}
export interface MatchApplyLineSpec {
  bill_line_id: UuidString;
  po_line_id: UuidString;
  mode: "two_way" | "three_way";
  allocations: ReceiptAllocSpec[];
}
export interface MatchApplySpec {
  bill_id: UuidString;
  lines: MatchApplyLineSpec[];
}
export interface MatchDecideSpec {
  match_id: UuidString;
  decision: string;
  reason: string | null;
}
export interface MatchPolicySpec {
  book_id: UuidString | null;
  price_tolerance_pct: MoneyString;
  qty_tolerance_pct: MoneyString;
}
export interface StockReceiveLineSpec {
  receipt_line_id: UuidString;
  item_id: UuidString;
  location_id: UuidString | null;
  uom: string | null;
  unit_cost: MoneyString | null;
}
export interface StockReceiveSpec {
  receipt_id: UuidString;
  warehouse_id?: UuidString | null;
  book_id: UuidString;
  accounting_date: string /* YYYY-MM-DD */;
  offset_account_number: string;
  lines: StockReceiveLineSpec[];
  accrue_only?: UuidString[];
}
export interface PoCancelLineSpec {
  po_line_id: UuidString;
  cancel_qty: MoneyString;
}
export interface PoCancelSpec {
  po_id: UuidString;
  lines: PoCancelLineSpec[];
  reason: string | null;
}
export interface PoLineSpec {
  requisition_line_id: UuidString | null;
  line_kind: string;
  description: string;
  catalog_item_id: UuidString | null;
  uom_code: string | null;
  ordered_qty: MoneyString;
  unit_price: MoneyString;
  over_tolerance_pct: MoneyString;
  account_id: UuidString | null;
  dimension_set_id: UuidString | null;
}
export interface PoCreateSpec {
  book_id: UuidString | null;
  party_id: UuidString;
  budget_id: UuidString | null;
  currency: string;
  po_ref: string | null;
  lines: PoLineSpec[];
}
export interface PoDecideSpec {
  po_id: UuidString;
  decision: string;
  reason: string | null;
}
export interface MarkBilledLineSpec {
  po_line_id: UuidString;
  billed_qty: MoneyString;
}
export interface MarkBilledSpec {
  po_id: UuidString;
  invoice_ref: string;
  lines: MarkBilledLineSpec[];
}
export interface MarkPaidLineSpec {
  po_line_id: UuidString;
  paid_amount: MoneyString;
}
export interface MarkPaidSpec {
  po_id: UuidString;
  settlement_ref: string;
  lines: MarkPaidLineSpec[];
}
export interface PoRetryCommitSpec {
  po_id: UuidString;
}
export interface PoSubmitSpec {
  po_id: UuidString;
}
export interface ReceiptToleranceDecideSpec {
  receipt_id: UuidString;
  decision: string;
  reason: string | null;
}
export interface ReceiptLineSpec {
  po_line_id: UuidString;
  quantity: MoneyString;
}
export interface ReceiptRecordSpec {
  po_id: UuidString;
  doc_kind: string;
  receipt_ref: string;
  doc_date: string /* YYYY-MM-DD */;
  evidence_id: UuidString | null;
  lines: ReceiptLineSpec[];
}
export interface RequisitionCancelSpec {
  requisition_id: UuidString;
  reason: string | null;
}
export interface RequisitionConvertSpec {
  requisition_id: UuidString;
  party_id: UuidString;
  lines: PoLineSpec[];
}
export interface RequisitionLineSpec {
  line_kind: string;
  description: string;
  catalog_item_id: UuidString | null;
  uom_code: string | null;
  quantity: MoneyString;
  estimated_unit_price: MoneyString;
  account_id: UuidString | null;
  dimension_set_id: UuidString | null;
}
export interface RequisitionCreateSpec {
  book_id: UuidString | null;
  budget_id: UuidString | null;
  party_id: UuidString | null;
  currency: string;
  needed_by: string /* YYYY-MM-DD */ | null;
  justification: string | null;
  lines: RequisitionLineSpec[];
}
export interface RequisitionDecideSpec {
  requisition_id: UuidString;
  decision: string;
  reason: string | null;
}
export interface RequisitionRetrySpec {
  requisition_id: UuidString;
}
export interface RequisitionSubmitSpec {
  requisition_id: UuidString;
}
export interface AllocationRunSpec {
  driver_id: UuidString;
  pool_amount: MoneyString;
  currency: string;
  source_ref: string;
  as_of: string /* YYYY-MM-DD */;
}
export interface BudgetTransitionSpec {
  budget_id: UuidString;
  expected_version: number;
}
export interface CommitmentTransitionSpec {
  commitment_id: UuidString;
  expected_version: number;
}
export interface CommitmentConsumeSpec {
  commitment_id: UuidString;
  amount: MoneyString;
  expected_version: number;
}
export interface CommitmentCreateSpec {
  project_id: UuidString;
  budget_id: UuidString | null;
  approval_id: UuidString | null;
  party_id: UuidString | null;
  description: string;
  currency: string;
  amount: MoneyString;
}
export interface CommitmentReleaseSpec {
  commitment_id: UuidString;
  amount: MoneyString | null;
  expected_version: number;
}
export interface CostEntryCreateSpec {
  project_id: UuidString;
  cost_center_id: UuidString | null;
  supplier_party_id: UuidString | null;
  entry_date: string /* YYYY-MM-DD */;
  description: string;
  currency: string;
  amount: MoneyString;
  classification: string;
  dedupe_key: string;
}
export interface CostEntryTransitionSpec {
  cost_entry_id: UuidString;
  transition: string;
  expected_version: number;
}
export interface CostCenterCreateSpec {
  code: string;
  name: string;
  manager_id: UuidString | null;
}
export interface DriverCreateSpec {
  code: string;
  name: string;
  spec: JsonValue;
}
export interface EntryBillingSpec {
  entry_kind: string;
  entry_id: UuidString;
  billed_ref: string;
}
export interface MilestoneCreateSpec {
  project_id: UuidString;
  seq: number;
  name: string;
  due_date: string /* YYYY-MM-DD */ | null;
  amount: MoneyString | null;
  currency: string | null;
}
export interface MilestoneTransitionSpec {
  milestone_id: UuidString;
  transition: string;
  expected_version: number;
}
export interface ProjectCreateSpec {
  code: string;
  name: string;
  book_id: UuidString | null;
  customer_party_id: UuidString | null;
  cost_center_id: UuidString | null;
  default_rate_profile_id: UuidString | null;
  currency: string;
  start_date: string /* YYYY-MM-DD */ | null;
  end_date: string /* YYYY-MM-DD */ | null;
  privacy: string;
}
export interface ProjectTransitionSpec {
  project_id: UuidString;
  transition: string;
  expected_version: number;
}
export interface RateProfileCreateSpec {
  name: string;
  currency: string;
}
export interface RateLineSpec {
  rate_key: string;
  unit_price: MoneyString;
}
export interface RateVersionCreateSpec {
  rate_profile_id: UuidString;
  effective_from: string /* YYYY-MM-DD */;
  effective_to: string /* YYYY-MM-DD */ | null;
  lines: RateLineSpec[];
}
export interface RateVersionTransitionSpec {
  rate_version_id: UuidString;
  transition: string;
  expected_version: number;
}
export interface TemplateVersionSpec {
  template_id: UuidString;
  effective_from: string /* YYYY-MM-DD */;
  spec: JsonValue;
}
export interface TemplateCancelSpec {
  template_id: UuidString;
  effective: string;
  as_of: string /* YYYY-MM-DD */;
  expected_version: number;
}
export interface TemplateCreateSpec {
  code: string;
  book_id: UuidString;
  project_id: UuidString | null;
  party_id: UuidString;
  document_kind: string;
  generation_mode: string;
  currency: string;
  frequency: string;
  start_date: string /* YYYY-MM-DD */;
  end_date: string /* YYYY-MM-DD */ | null;
  cycles_total: number | null;
  renewal: string;
  renewal_cycles: number | null;
  max_renewals: number | null;
  spec: JsonValue;
}
export interface OccurrenceGenerateSpec {
  template_id: UuidString;
  occurrence_key: string | null;
}
export interface TemplateRenewSpec {
  template_id: UuidString;
  expected_version: number;
}
export interface OccurrenceRepairSpec {
  template_id: UuidString;
  occurrence_key: string;
}
export interface RecurringScanSpec {
  template_id: UuidString | null;
  as_of: string /* YYYY-MM-DD */;
  enqueue: boolean;
}
export interface TemplateTransitionSpec {
  template_id: UuidString;
  transition: string;
  expected_version: number;
}
export interface UsageRecordSpec {
  template_id: UuidString;
  period_key: string;
  usage_key: string;
  quantity: MoneyString;
  uom_code: string | null;
  memo: string | null;
}
export interface TimeEntryCreateSpec {
  project_id: UuidString;
  cost_center_id: UuidString | null;
  worker_principal_id: UuidString;
  worker_kind: string;
  rate_key: string;
  work_date: string /* YYYY-MM-DD */;
  hours: MoneyString;
  classification: string;
  memo: string | null;
}
export interface TimeEntryPriceSpec {
  time_entry_id: UuidString;
  rate_profile_id: UuidString | null;
  expected_version: number;
}
export interface TimeEntryTransitionSpec {
  time_entry_id: UuidString;
  transition: string;
  expected_version: number;
}
export interface WipEvaluateSpec {
  project_id: UuidString;
  policy_id: UuidString;
  as_of: string /* YYYY-MM-DD */;
}
export interface WipRecognizeSpec {
  project_id: UuidString;
  policy_id: UuidString;
  as_of: string /* YYYY-MM-DD */;
  approval_id: UuidString;
}
export interface WipPolicyCreateSpec {
  code: string;
  name: string;
  method: string;
}
export interface OpenConnectionSpec {
  provider: string;
  connection_key: string;
  mode: "sandbox" | "live";
  webhook_secret: string;
  bank_account_id: UuidString;
}
export interface RequestActivationSpec {
  connection_id: UuidString;
}
export interface AttestSpec {
  dispatch_id: UuidString;
  outcome: string;
  attestation_ref: string;
}
export interface ReconcileSpec {
  dispatch_id: UuidString;
}
export interface SettlementLandSpec {
  report_row_id: UuidString;
}
export interface SettlementPullSpec {
  connection_id: UuidString;
  window_from: string /* YYYY-MM-DD */;
  window_to: string /* YYYY-MM-DD */;
}
export interface WebhookSpec {
  provider: string;
  connection_key: string;
  external_event_id: string;
  timestamp: number;
  raw: string;
  signature: string;
}
export interface DisputeSpec {
  open_item_id: UuidString;
  reason: string;
  due_at: string /* RFC3339 */ | null;
}
export interface PromiseSpec {
  open_item_id: UuidString;
  promised_date: string /* YYYY-MM-DD */;
  note: string | null;
}
export interface ResolveDisputeSpec {
  open_item_id: UuidString;
  resolution: string;
}
export interface ConvertQuoteSpec {
  quote_header_id: UuidString;
}
export interface TolerancePolicy {

}
export interface GenerateSpec {
  session_id: UuidString;
  policy: TolerancePolicy;
}
export interface IgnoreSpec {
  session_id: UuidString;
  bank_line_id: UuidString;
  reason: string;
}
export interface ParkSpec {
  session_id: UuidString;
  bank_line_id: UuidString;
  reason: string | null;
}
export interface CommitSpec {
  match_id: UuidString;
  expected_version: number | null;
  accounting_date: string /* YYYY-MM-DD */ | null;
}
export interface ConfirmSpec {
  match_id: UuidString;
  expected_version: number | null;
}
export interface RejectSpec {
  match_id: UuidString;
  reason: string | null;
}
export interface OpenSessionSpec {
  bank_account_id: UuidString;
  window_start: string /* YYYY-MM-DD */;
  window_end: string /* YYYY-MM-DD */;
  opening_balance: MoneyString;
  closing_balance: MoneyString;
  statement_reference: string | null;
}
export interface ExecuteBillingSpec {
  contract_id: UuidString;
  billing_event_id: UuidString;
  book_id: UuidString;
  accounting_date: string /* YYYY-MM-DD */;
  document_ref: string | null;
}
export interface CompleteSpec {
  contract_id: UuidString;
}
export interface ObligationSpec {
  obligation_key: string;
  description: string;
  allocated_price: string;
  service_start: string /* YYYY-MM-DD */;
  service_end: string /* YYYY-MM-DD */;
}
export interface BillingEventSpec {
  billing_date: string /* YYYY-MM-DD */;
  amount: string;
  document_ref: string | null;
}
export interface EnvelopeSourceRef {
  kind: string;
  id: string;
  version: string | null;
}
export interface CreateContractSpec {
  code: string;
  party_id: UuidString | null;
  currency: string;
  recognition_profile: string;
  transaction_price: string;
  obligations: ObligationSpec[];
  billing_schedule: BillingEventSpec[];
  deferral_account_number: string;
  revenue_account_number: string;
  billing_account_number: string;
  source_refs: EnvelopeSourceRef[];
}
export interface ModifySpec {
  contract_id: UuidString;
  expected_version_no: number;
  effective_date: string /* YYYY-MM-DD */;
  modification_kind: string;
  recognition_profile: string;
  transaction_price: string;
  obligations: ObligationSpec[];
  billing_schedule: BillingEventSpec[];
  deferral_account_number: string;
  revenue_account_number: string;
  billing_account_number: string;
  source_refs: EnvelopeSourceRef[];
}
export interface PositionSpec {
  contract_id: UuidString;
}
export interface IssueCreditSpec {
  contract_id: UuidString;
  book_id: UuidString;
  credit_date: string /* YYYY-MM-DD */;
  amount: string;
  reason: string;
  document_ref: string | null;
}
export interface ExecuteRecognitionSpec {
  contract_id: UuidString;
  occurrence_id: UuidString;
  book_id: UuidString;
  accounting_date: string /* YYYY-MM-DD */;
}
export interface ScanSpec {
  contract_id: UuidString | null;
  kind: string;
  as_of: string /* YYYY-MM-DD */;
  enqueue: boolean;
}
export interface SimulationLimits {
  max_baseline_lines: number;
  max_hypothetical_lines: number;
  max_batches: number;
  max_statement_ms: number | null;
}
export interface OpenSpec {
  manifest_id: UuidString;
  label: string;
  assumptions: JsonValue;
  limits: SimulationLimits | null;
}
export interface RunSpec {
  scenario_id: UuidString;
}
export interface CaptureSpec {
  report_kind: string;
  book_id: UuidString | null;
  window_from: string /* YYYY-MM-DD */ | null;
  accounting_cutoff: string /* YYYY-MM-DD */;
}
export interface AssumptionSpec {
  kind: string;
  amount: MoneyString;
  currency: string /* ISO 4217 */;
  expected_date: string /* YYYY-MM-DD */;
  source_label: string;
  source_as_of: string /* YYYY-MM-DD */;
  party_id: UuidString | null;
  note: string | null;
}
export interface WithdrawSpec {
  assumption_id: UuidString;
  note: string | null;
}
export interface CashAccountSpec {
  cash_key: string;
  account_id: UuidString;
  bank_account_id: UuidString | null;
  role: string;
  currency: string /* ISO 4217 */;
  restricted_amount: MoneyString;
  restricted_reason: string | null;
  status: string;
}
export interface ForecastSpec {
  as_of: string /* YYYY-MM-DD */;
  source_max_age_secs: number;
  notes: string | null;
}
export interface ScenarioOutflow {
  week_index: number;
  amount: MoneyString;
  note: string;
}
export interface ScenarioModel {
  receipt_haircut_percent: MoneyString;
  payment_delay_weeks: number;
  extra_outflows: ScenarioOutflow[];
}
export interface ScenarioSpec {
  base_run_id: UuidString;
  label: string;
  model: ScenarioModel;
}
export interface SuggestionSpec {
  kind: string;
  forecast_run_id: UuidString | null;
  party_id: UuidString;
  beneficiary_id: UuidString;
  funding_account_id: UuidString;
  value_date: string /* YYYY-MM-DD */;
  targets: PaymentTarget[];
  note: string | null;
}
export interface NewApproval {
  operation: string;
  contract_version: number;
  bound_digest: string;
  source_kind: string | null;
  source_id: string | null;
  source_version: number | null;
  amount: string | null;
  currency: string | null;
  beneficiary_id: UuidString | null;
  beneficiary_revision: number | null;
  policy_versions: JsonValue;
  approver_spec: JsonValue;
  ttl_secs: number | null;
  impact_preview: JsonValue;
  proposal_ref: string | null;
  request_nonce: number;
  create_work_item: boolean;
  book_id: UuidString | null;
}
export interface ObservedFacts {
  source_version: number | null;
  beneficiary_revision: number | null;
}
export interface ExecuteInput {
  intent: JsonValue;
  preview_id: UuidString | null;
  approval_id: UuidString | null;
  observed: ObservedFacts;
}
export interface TypesPolicyInput {
  command_type: string;
  contract_version: number;
  book_id: UuidString | null;
  target: JsonValue | null;
  payload_digest: string;
  facts: JsonValue;
}
export interface NewPolicyRule {
  rule_key: string;
  name: string;
  ordinal: number;
  effect: "allow" | "deny" | "require_approval";
  condition: JsonValue;
  approval_spec: JsonValue | null;
}
export interface NewPolicySet {
  name: string;
  description: string | null;
  default_effect: "allow" | "deny" | "require_approval";
  rules: NewPolicyRule[];
  activate: boolean;
}
export interface NewPreview {
  command_type: string;
  contract_version: number;
  book_id: UuidString | null;
  bound_digest: string;
  target: JsonValue | null;
  intended_effects: JsonValue;
  plan_extra: JsonValue;
  evidence_refs: JsonValue;
  policy_set_name: string;
  policy_facts: JsonValue;
  ttl_secs: number | null;
}
export interface NewWorkItem {
  item_type: string;
  book_id: UuidString | null;
  source_kind: string | null;
  source_id: string | null;
  source_version: number | null;
  title_key: string;
  safe_parameters: JsonValue;
  reason_code: string | null;
  priority: number;
  due_at: string /* RFC3339 */ | null;
  queue: string;
  available_actions: JsonValue;
  blocked_reasons: JsonValue;
  evidence_refs: JsonValue;
  required: boolean;
  dedupe_key: string;
}
export interface TransitionSpec {
  to: "open" | "in_progress" | "blocked" | "snoozed" | "resolved" | "dismissed" | "superseded";
  worker: string | null;
  fencing: number | null;
  resolution: string | null;
  snoozed_until: string /* RFC3339 */ | null;
  blocked_reasons: JsonValue | null;
}
export interface FindingQuery {
  state: "open" | "acked" | "resolved" | null;
  control_key: string | null;
  limit: number;
}
export interface BillFilter {
  party_id: UuidString | null;
  lifecycle: "received" | "submitted" | "approved" | "rejected" | "posted" | "cancelled" | "duplicate" | null;
  cursor: string | null;
  limit: number;
}
export interface RowsOpenItemFilter {
  party_id: UuidString | null;
  lifecycle: "open" | "settled" | "written_off" | "closed" | null;
  hold_state: "none" | "on_hold" | null;
  cursor: string | null;
  limit: number;
}
export interface AgingSpec {
  as_of: string /* YYYY-MM-DD */;
  party_id: UuidString | null;
  book_id: UuidString | null;
  currency: string | null;
  bucket_days: number[] | null;
  limit: number;
  cursor: string | null;
}
export interface StatementSpec {
  party_id: UuidString;
  from: string /* YYYY-MM-DD */;
  to: string /* YYYY-MM-DD */;
  book_id: UuidString | null;
  currency: string | null;
  limit: number;
  cursor: string | null;
}
export interface TieOutSpec {
  as_of: string /* YYYY-MM-DD */;
  book_id: UuidString | null;
  currency: string | null;
}
export interface MoneySnapshotSpec {
  as_of: string /* YYYY-MM-DD */;
  book_id: UuidString | null;
  currency: string | null;
}
export interface ActivitySpec {
  book_id: UuidString | null;
  from: string /* YYYY-MM-DD */ | null;
  to: string /* YYYY-MM-DD */;
  manifest_id: UuidString | null;
  account_id: UuidString | null;
  currency: string | null;
  cursor: string | null;
  limit: number | null;
}
export interface LinesSpec {
  book_id: UuidString | null;
  from: string /* YYYY-MM-DD */ | null;
  to: string /* YYYY-MM-DD */ | null;
  manifest_id: UuidString | null;
  account_id: UuidString | null;
  currency: string | null;
  cursor: string | null;
  limit: number | null;
}
export interface LineageSpec {
  journal_id: UuidString | null;
  line_id: UuidString | null;
  manifest_id: UuidString | null;
  account_id: UuidString | null;
  bound_at_manifest: boolean;
}
export interface CoverageSpec {
  book_id: UuidString | null;
}
export interface ConsMember {
  member_id: UuidString;
  cons_group_id: UuidString;
  source_entity_id: UuidString;
  source_tenant_id: UuidString;
  source_book_id: UuidString;
  ownership_pct: MoneyString;
  effective_from: string /* YYYY-MM-DD */;
  effective_to: string /* YYYY-MM-DD */ | null;
  included: boolean;
  status: "active" | "removed";
  authorized_by: UuidString;
  authorized_principal_kind: string;
  authorized_membership_id: UuidString;
  authorized_version: number;
  version: number;
  created_command_id: UuidString;
}
export interface Lease {
  owner: string;
  fencing: number;
  lease_ms: number;
}
