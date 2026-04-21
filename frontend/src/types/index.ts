export type AccountType = "ASSET" | "LIABILITY" | "EQUITY" | "REVENUE" | "EXPENSE";
export type JournalEntryStatus = "DRAFT" | "POSTED" | "VOIDED";
export type InvoiceStatus = "DRAFT" | "SENT" | "PARTIALLY_PAID" | "PAID" | "OVERDUE" | "WRITTEN_OFF";
export type PayrollStatus = "PENDING" | "PROCESSED" | "APPROVED" | "PAID";
export type ReconciliationStatus = "UNMATCHED" | "MATCHED" | "RECONCILED";

export interface Money {
  amount: string;
  currency: string;
}

export interface Account {
  code: string;
  name: string;
  type: AccountType;
  parentCode: string | null;
  balance: Money;
}

export interface JournalLine {
  accountCode: string;
  accountName: string;
  debit: Money;
  credit: Money;
  description: string;
}

export interface JournalEntry {
  id: string;
  entryDate: string;
  description: string;
  lines: JournalLine[];
  status: JournalEntryStatus;
  reference: string | null;
  createdBy: string;
  entityId: string;
  createdAt: string;
}

export interface InvoiceLineItem {
  description: string;
  quantity: number;
  unitPrice: Money;
  taxRate: string;
  total: Money;
}

export interface Invoice {
  id: string;
  invoiceNumber: string;
  counterparty: string;
  issueDate: string;
  dueDate: string;
  lineItems: InvoiceLineItem[];
  subtotal: Money;
  taxAmount: Money;
  total: Money;
  paidAmount?: Money;
  status: InvoiceStatus;
  entityId: string;
  notes?: string | null;
}

export interface PayrollRun {
  id: string;
  period: string;
  employeeCount: number;
  grossTotal: Money;
  taxWithheld: Money;
  netPay: Money;
  status: PayrollStatus;
  entityId: string;
}

export interface InventoryItem {
  id: string;
  sku: string;
  name: string;
  quantity: number;
  unitCost: Money;
  totalValue: Money;
  entityId: string;
  issuedCost?: Money;
}

export interface BankConnection {
  id: string;
  entityId: string;
  provider: string;
  status: string;
  lastSyncAt: string | null;
}

export interface BankTransaction {
  id: string;
  date: string;
  description: string;
  amount: Money;
  category: string | null;
  reconciliationStatus: ReconciliationStatus;
  matchedEntryId: string | null;
}

export interface TrialBalanceRow {
  accountCode: string;
  accountName: string;
  accountType: AccountType;
  debit: Money;
  credit: Money;
}

export interface FinancialStatement {
  title: string;
  periodStart: string;
  periodEnd: string;
  sections: FinancialStatementSection[];
  generatedAt: string;
}

export interface FinancialStatementSection {
  title: string;
  rows: { label: string; amount: Money }[];
  total: Money;
}

export interface AuditLogEntry {
  id: string;
  aggregateId: string;
  aggregateType: string;
  eventType: string;
  occurredAt: string;
  actorId: string;
  actorName: string;
  payload: Record<string, unknown>;
}

export interface CopilotSuggestion {
  id: string;
  type: string;
  description: string;
  payload: Record<string, unknown>;
  status: "pending" | "approved" | "rejected";
  requires_approval?: boolean;
  rationale?: string | null;
  ai_generated?: boolean;
}

export interface CopilotMessage {
  id: string;
  role: "user" | "assistant";
  content: string;
  timestamp: string;
  suggestions?: CopilotSuggestion[];
}

export interface CopilotChatResponse {
  message: CopilotMessage;
  context: Record<string, unknown>;
}

export interface PipelineTask {
  taskId: string;
  status: string;
  pipeline?: string;
  result?: Record<string, unknown>;
  updatedAt?: string;
}

export interface TaxDeadline {
  id: string;
  name: string;
  dueDate: string;
  jurisdiction: string;
  status: "upcoming" | "due_soon" | "overdue" | "filed";
}

export type UserRole =
  | "owner"
  | "admin"
  | "accountant"
  | "viewer"
  | "org:admin"
  | "entity:controller"
  | "team:accountant"
  | "team:viewer"
  | "audit:reader";

export interface FeatureFlags {
  copilot_chat: boolean;
  ai_pipeline: boolean;
  ai_optimization: boolean;
  digital_signing: boolean;
  tax_filing: boolean;
  pro_mode: boolean;
  mna_analysis: boolean;
}

export interface User {
  id: string;
  email: string;
  name: string;
  role: UserRole;
  orgId: string;
  subscriptionTier?: string;
}

export interface Organisation {
  id: string;
  name: string;
  entities: LegalEntity[];
}

export interface LegalEntity {
  id: string;
  name: string;
  jurisdiction: string;
  baseCurrency: string;
}

export interface TaxFiling {
  id: string;
  entity_id: string;
  org_id: string;
  jurisdiction: string;
  period_start: string;
  period_end: string;
  filing_type: string;
  status: "draft" | "pending_approval" | "submitted" | "accepted" | "rejected";
  filing_data: Record<string, unknown>;
  filing_reference: string | null;
  approver_id: string | null;
  submitted_at: string | null;
  created_at: string | null;
}

export interface AIUsageSummary {
  org_id: string;
  subscription_tier: string;
  current_month_tokens: number;
  monthly_limit: number | null;
  unlimited: boolean;
  feature_flags: FeatureFlags;
}

export interface AuthResponse {
  access_token: string;
  refresh_token: string;
  user: User;
  organisation: Organisation;
  subscription_tier?: string;
  feature_flags?: FeatureFlags;
}

export interface BillingPlan {
  id: string;
  name: string;
  billing_interval: string;
  amount: number;
  currency: string;
  feature_tier: string;
  is_active: boolean;
  display_order: number;
}

export interface OrgSubscription {
  id: string;
  org_id: string;
  plan: BillingPlan | null;
  status: string;
  current_period_start: string | null;
  current_period_end: string | null;
  cancel_at_period_end: boolean;
}

export interface BillingInvoiceItem {
  id: string;
  org_id: string;
  amount: number;
  currency: string;
  status: string;
  pdf_url: string | null;
  created_at: string;
}

export interface OrgProfile {
  id: string;
  name: string;
  country_code: string;
  legal_type: string | null;
  industry: string | null;
  timezone: string;
  subscription_tier: string;
  is_active: boolean;
}

export interface EntityProfile {
  id: string;
  org_id: string;
  name: string;
  jurisdiction: string;
  base_currency: string;
  legal_form: string | null;
  industry: string | null;
  is_active: boolean;
}

export interface RolePreset {
  id: string;
  name: string;
  description: string;
  is_system: boolean;
  org_id: string | null;
  permissions: string[];
}

export interface Permission {
  id: string;
  module: string;
  action: string;
  key: string;
  description: string;
}

export interface Member {
  id: string;
  email: string;
  full_name: string;
  phone: string | null;
  permissions: string[];
  joined_at: string | null;
}

export interface HealthSummary {
  cash_runway_days: number | null;
  overdue_invoice_count: number;
  overdue_invoice_total: Record<string, string>;
  next_tax_deadline_days: number | null;
  next_tax_jurisdiction: string | null;
  reconciliation_lag_days: number | null;
}
