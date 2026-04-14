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

export interface User {
  id: string;
  email: string;
  name: string;
  role: UserRole;
  orgId: string;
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

export interface AuthResponse {
  access_token: string;
  refresh_token: string;
  user: User;
  organisation: Organisation;
}
