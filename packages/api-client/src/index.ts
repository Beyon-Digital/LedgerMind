export {
  configureClientEnvironment,
  clientEnvironment,
  resetClientEnvironment,
} from "./env";
export type { ClientEnvironment } from "./env";
export { ApiError, errorKind } from "./errors";
export type { ApiErrorKind } from "./errors";
export { requestJson, apiFetch } from "./http";
export type { CallOptions, StreamedResponse } from "./http";
export { accountingApi } from "./accounting";
export type { TenantsPayload } from "./accounting";
export {
  rawUpload,
  downloadRaw,
  documentContentType,
  documentFileExtension,
} from "./upload";
export {
  documentApi,
  documentSuggestions,
  reviewedDocumentFields,
  extractionError,
  statementCsv,
  statementCsvMapping,
  importReviewedStatement,
  billLinesMatchTotal,
} from "./documents";
export type {
  ExtractionJob,
  DocumentLine,
  DocumentSourceBinding,
  DocumentSuggestions,
  StatementTransaction,
  StatementSource,
} from "./documents";
export { copilotApi, isInsufficientCredits } from "./copilot";
export {
  triggerKindWords,
  triggerStartedText,
  triggerMessageText,
  triggerFailureWords,
  triggerRunAttention,
  TRIGGER_RUN_TITLE,
  TRIGGER_RUN_WINDOW_DAYS,
} from "./copilot-triggers";
export type { TriggerRunAttention } from "./copilot-triggers";
export { SseFrameParser, subscribeRunEvents } from "./sse";
export type { RunEventHandlers } from "./sse";
export {
  scaledMoney,
  formatScaled,
  sumMoney,
  isMoneyString,
  displayMoney,
  rollupJournalLines,
} from "./money";
export { formatMoney } from "./money-format";
export {
  NO_STREAK,
  dayKey,
  liveStreak,
  moneyShare,
  recordDay,
  streakWeek,
  todayChecks,
  todayProgress,
} from "./today";
export type { Streak, TodayCheck, TodayCheckId, TodayInput } from "./today";
export {
  businessToday,
  dayIn,
  indiaToday,
  setBusinessZoneSource,
} from "./business-day";
export * from "./types";
export * from "./copilot-types";
export {
  sha256Hex,
  commandIdempotencyKey,
  keyedByContent,
} from "./idempotency";
export { financeV2Api, financeV2, unwrapV2Read } from "./finance-v2";
export { taxV2Api } from "./tax-v2";
export {
  taxDateLabel,
  ratesInWords,
  codeWithRates,
  taxSourceView,
  taxSourceLabel,
  notTaxableWords,
  unresolvedWords,
  canChangeLineTax,
  parseTaxRefusal,
  findTaxRefusal,
  refusalSentence,
  refusalAction,
  describeTaxRefusal,
  GST_STATES,
  stateLabel,
  placeWords,
  headerPlace,
  REASON_MAX,
  choiceValue,
  parseChoiceValue,
  choiceModel,
  reasonRequired,
  reasonError,
  carriedLineFields,
  lineSetPayload,
  creditPayload,
  codeWordsOf,
} from "./line-tax";
export type {
  StoredDocumentLine,
  TaxSourceIcon,
  TaxSourceView,
  TaxRefusalKind,
  TaxRefusal,
  RefusalContext,
  RefusalAction,
  DescribedRefusal,
  HeaderPlace,
  LineChoice,
  ChoiceOption,
  ChoiceModel,
} from "./line-tax";
export type {
  TaxEntityKind,
  TaxRuleComponent,
  TaxRuleDefinition,
  TaxProfileCode,
  TaxEngine,
  TaxCatalogQuery,
  TaxCatalog,
  SaveTaxProfileInput,
  TaxProfile,
  TaxPreviewQuery,
  TaxPreviewResult,
  TaxAccountRole,
  TaxPack,
  TaxRegistration,
  EnableTaxRegistrationInput,
  TaxReportQuery,
  TaxReportRow,
  TaxReport,
  DocumentTaxSource,
  DocumentTaxCodeOption,
  DocumentPlaceOfSupply,
  DraftLineTax,
  DraftTaxHeader,
  DraftTaxPreviewLine,
  DraftTaxPreview,
} from "./tax-v2";
export type {
  CommandReceipt,
  CommandEffect,
  CommandEnvelope,
  ExecutionResult,
  Paged,
  JsonValue,
  JsonRecord,
  MoneyString,
  UuidString,
  OutcomeLookup,
  CapabilityEntry,
  CapabilitiesReport,
  ProvisioningOperation,
  ProvisionCompanyInput,
  IdentityEntity,
  BookRead,
  FiscalYearRead,
  FiscalPeriodRead,
  AccountRead,
  JournalRead,
  JournalReverseInput,
  WatermarkRead,
} from "./finance-v2";
export {
  readableChangeV2,
  readableView,
  ruleWords,
  approvalWords,
} from "./readable";
export type {
  ReadableChangeV2,
  ReadableView,
  ReadableChangeEntry,
  ReadableAccounts,
  ReadableAccountLine,
  ReadableTax,
  ReadableTaxByCode,
  ReadableLineV2,
  ReadableModelText,
  TaxRole,
  RuleWords,
  ApprovalWords,
} from "./readable";
export { AI_ACTIVITY_CHANNELS, AI_ACTIVITY_OUTCOMES } from "./activity";
export type {
  AgentActivityAcknowledgeInput,
  AgentActivityAcknowledgeResult,
  AgentActivityUndoInput,
  AgentActivityUndoResult,
  AiActivityChannel,
  AiActivityEntry,
  AiActivityKind,
  AiActivityOutcome,
  AiActivityPage,
  AiActivityParams,
  DoneForYouAction,
  DoneForYouItem,
  DoneForYouPage,
  DoneForYouPerson,
  DoneForYouRecord,
  DoneForYouState,
  DoneForYouUndo,
} from "./activity";
export { COMING_UP_KINDS } from "./autonomy";
export type {
  AppliablePreset,
  ApplyPresetInput,
  ApplyPresetResult,
  Autonomy,
  AutonomyPreset,
  AutonomyRule,
  ComingUpItem,
  ComingUpKind,
  ComingUpPage,
} from "./autonomy";
export type { InboxState, MarkSeenInput, MarkSeenResult } from "./inbox";
export type {
  AgentSuggestionRejectInput,
  AgentSuggestionRejectResult,
  NeedAction,
  NeedDecide,
  NeedItem,
  NeedKind,
  NeedOpen,
  NeedRecordRef,
  NeedWaiting,
  NeedsYouPage,
} from "./needs-you";
export {
  ANY_FILTER,
  CHANNEL_LABELS,
  CHANNEL_OPTIONS,
  OUTCOME_LABELS,
  OUTCOME_OPTIONS,
  absoluteWhen,
  asDoneItem,
  channelFilter,
  channelLabel,
  outcomeFilter,
  outcomeTone,
  rangeError,
  undoNote,
} from "./activity-words";
export type { FilterOption } from "./activity-words";
export {
  actCopy,
  applyRefusal,
  canonicalCap,
  capError,
  changedLine,
  confirmWords,
  hasNoActivePolicy,
} from "./autonomy-words";
export type { PresetChoice, PresetRefusal } from "./autonomy-words";
export { dayHeading, groupByDay } from "./coming-up-words";
export {
  compensationRecord,
  dateInOpenPeriod,
  dayBefore,
  itemTitle,
  lacksPermission,
  memberName,
  openBounds,
  openPeriodsWords,
  openableRecord,
  orderForReview,
  personName,
  standing,
  undoRefusal,
  undoSentence,
} from "./done-for-you-words";
export type { MemberName, OpenPeriod, UndoRefusal } from "./done-for-you-words";
export {
  MAX_LABEL,
  RECORD_KINDS,
  contextRefOf,
  contextSearch,
  isRecordKind,
  recordFromParams,
  recordFromSearch,
  recordKey,
  recordKindWords,
  recordLabel,
} from "./copilot-record";
export type { RecordKind, RecordRef } from "./copilot-record";
export {
  PERMISSION_TEXT,
  decisionErrorText,
  describePayload,
  formatAmount,
  needWhen,
  relativeWords,
} from "./surface-words";
export type { DescribedField } from "./surface-words";
export * from "./gst";
export * from "./enterprise";
export * from "./migration";
export * from "./gmail";

export * from "./gst-import";
export * from "./statement-import";
export * from "./payment-runs";
export * from "./payroll";
export * from "./ai-records";
export * from "./bank-rules";
export * from "./list-sort";
export * from "./reports";
export * from "./budgets";
export * from "./purchase-credit";
export { runErrorText } from "./run-error";
export {
  CLIENT_STATUS_LABELS,
  FIRM_CLIENT_ROLES,
  FIRM_REFUSALS,
  FIRM_ROLES,
  assignableRoles,
  clientStatuses,
  firmApi,
  firmRoleLabel,
  roleWithin,
} from "./firm";
export type {
  CreatedFirmLink,
  Firm,
  FirmAssignment,
  FirmAttachment,
  FirmClient,
  FirmClientCurrencyTotals,
  FirmClientRole,
  FirmClientStatus,
  FirmClientSummary,
  FirmCloseState,
  FirmInboxItem,
  FirmInboxPage,
  FirmLink,
  FirmLinkKind,
  FirmMember,
  FirmMembership,
  FirmRole,
  NewFirmLink,
  WorkspaceFirm,
} from "./firm";
export {
  CHART_ACCOUNT_TYPES,
  CHART_IMPORT_MAX_BYTES,
  CHART_IMPORT_MAX_ROWS,
  OPTIONAL_SETUP_STEPS,
  canImportChart,
  chartTypeLabel,
  commandResult,
  onboardingApi,
  openingTotals,
} from "./onboarding";
export type {
  ChartAccountType,
  ChartApplied,
  ChartImportInput,
  ChartImportPreview,
  ChartPlanCounts,
  ChartPlanRow,
  ChartRowAction,
  ChartRowChange,
  ChartTemplateExport,
  FirmTemplate,
  FirmTemplateInput,
  FirmTemplateSummary,
  OpeningBatch,
  OpeningBatchItem,
  OpeningBatchLine,
  OpeningBatchRecord,
  OpeningItem,
  OpeningJournalLine,
  OpeningLine,
  OpeningPreview,
  OpeningPreviewTotals,
  OpeningRead,
  OpeningReverseInput,
  OpeningTotals,
  OptionalSetupStep,
  SetupChecklist,
  SetupHrefKind,
  SetupItem,
  SetupItemKey,
  SetupNeed,
  StarterChartApplied,
  StarterChartParams,
  StarterChartPreview,
  TemplateAccount,
  TemplateApplied,
  TemplateApplyInput,
} from "./onboarding";
export * from "./documents-out";
export * from "./india-tax";
export * from "./india-tax-words";
// Two modules have an `exportProblems`; each keeps a name of its own here.
export { exportProblems } from "./payment-runs";
export { exportProblems as taxExportProblems } from "./india-tax";
// India GST returns from the books.
export * from "./gst-returns";
export * from "./forecast-weeks";
export * from "./paying-accounts";
export * from "./country-defaults";
export * from "./statement-reading";
export * from "./statement-links";
