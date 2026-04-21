import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api } from "@/lib/api/client";
import type {
  Account,
  AIUsageSummary,
  AuditLogEntry,
  BankConnection,
  BankTransaction,
  CopilotChatResponse,
  CopilotMessage,
  CopilotSuggestion,
  FinancialStatement,
  InventoryItem,
  Invoice,
  JournalEntry,
  PayrollRun,
  PipelineTask,
  TaxDeadline,
  TaxFiling,
  TrialBalanceRow,
} from "@/types";

export function useAccounts(entityId: string | undefined) {
  return useQuery({
    queryKey: ["accounts", entityId],
    queryFn: () => api.get<Account[]>(`/ledger/accounts?entity_id=${entityId}`),
    enabled: !!entityId,
  });
}

export function useJournalEntries(entityId: string | undefined) {
  return useQuery({
    queryKey: ["journal-entries", entityId],
    queryFn: () => api.get<JournalEntry[]>(`/ledger/entries?entity_id=${entityId}`),
    enabled: !!entityId,
  });
}

export function useCreateJournalEntry() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (data: Record<string, unknown>) => api.post<JournalEntry>("/ledger/entries", data),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["journal-entries"] }),
  });
}

export function useInvoices(entityId: string | undefined) {
  return useQuery({
    queryKey: ["invoices", entityId],
    queryFn: () => api.get<Invoice[]>(`/invoices/?entity_id=${entityId}`),
    enabled: !!entityId,
  });
}

export function useCreateInvoice() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (data: Record<string, unknown>) => api.post<Invoice>("/invoices/", data),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["invoices"] }),
  });
}

export function useInvoiceAction(action: "send" | "write-off" | "payments") {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: ({ invoiceId, body }: { invoiceId: string; body?: Record<string, unknown> }) =>
      api.post<Invoice>(`/invoices/${invoiceId}/${action}`, body ?? {}),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["invoices"] }),
  });
}

export function useInvoiceAging(entityId: string | undefined) {
  return useQuery({
    queryKey: ["invoice-aging", entityId],
    queryFn: () => api.get<Record<string, string>>(`/invoices/aging?entity_id=${entityId}`),
    enabled: !!entityId,
  });
}

export function usePayrollRuns(entityId: string | undefined) {
  return useQuery({
    queryKey: ["payroll-runs", entityId],
    queryFn: () => api.get<PayrollRun[]>(`/payroll/runs?entity_id=${entityId}`),
    enabled: !!entityId,
  });
}

export function useCreatePayrollRun() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (data: Record<string, unknown>) => api.post<PayrollRun>("/payroll/runs", data),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["payroll-runs"] }),
  });
}

export function usePayrollAction(action: "process" | "approve" | "pay") {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (runId: string) => api.post<PayrollRun>(`/payroll/runs/${runId}/${action}`, {}),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["payroll-runs"] }),
  });
}

export function useInventoryItems(entityId: string | undefined) {
  return useQuery({
    queryKey: ["inventory", entityId],
    queryFn: () => api.get<InventoryItem[]>(`/inventory/items?entity_id=${entityId}`),
    enabled: !!entityId,
  });
}

export function useReceiveInventoryItem() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (data: Record<string, unknown>) => api.post<InventoryItem>("/inventory/items", data),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["inventory"] }),
  });
}

export function useIssueInventoryItem() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: ({ itemId, quantity }: { itemId: string; quantity: number }) => api.post<InventoryItem>(`/inventory/items/${itemId}/issue`, { quantity }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["inventory"] }),
  });
}

export function useBankConnections(entityId: string | undefined) {
  return useQuery({
    queryKey: ["bank-connections", entityId],
    queryFn: () => api.get<BankConnection[]>(`/reconciliation/connections?entity_id=${entityId}`),
    enabled: !!entityId,
  });
}

export function useConnectBank() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (data: Record<string, unknown>) => api.post<BankConnection>("/reconciliation/connections", data),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ["bank-connections"] });
      qc.invalidateQueries({ queryKey: ["bank-transactions"] });
      qc.invalidateQueries({ queryKey: ["reconciliation-summary"] });
    },
  });
}

export function useBankTransactions(entityId: string | undefined) {
  return useQuery({
    queryKey: ["bank-transactions", entityId],
    queryFn: () => api.get<BankTransaction[]>(`/reconciliation/transactions?entity_id=${entityId}`),
    enabled: !!entityId,
  });
}

export function useReconciliationSummary(entityId: string | undefined) {
  return useQuery({
    queryKey: ["reconciliation-summary", entityId],
    queryFn: () => api.get<Record<string, number>>(`/reconciliation/status?entity_id=${entityId}`),
    enabled: !!entityId,
  });
}

export function useMatchBankTransaction() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: ({ transactionId, journalEntryId, category }: { transactionId: string; journalEntryId: string; category?: string }) =>
      api.post<BankTransaction>(`/reconciliation/transactions/${transactionId}/match`, { journal_entry_id: journalEntryId, category }),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ["bank-transactions"] });
      qc.invalidateQueries({ queryKey: ["reconciliation-summary"] });
    },
  });
}

export function useReconcileBankTransaction() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (transactionId: string) => api.post<BankTransaction>(`/reconciliation/transactions/${transactionId}/reconcile`, {}),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ["bank-transactions"] });
      qc.invalidateQueries({ queryKey: ["reconciliation-summary"] });
    },
  });
}

export function useTrialBalance(entityId: string | undefined, periodStart?: string, periodEnd?: string) {
  return useQuery({
    queryKey: ["trial-balance", entityId, periodStart, periodEnd],
    queryFn: () => {
      const params = new URLSearchParams();
      if (entityId) params.set("entity_id", entityId);
      if (periodStart) params.set("period_start", periodStart);
      if (periodEnd) params.set("period_end", periodEnd);
      return api.get<TrialBalanceRow[]>(`/reports/trial-balance?${params}`);
    },
    enabled: !!entityId,
  });
}

export function useFinancialStatement(type: string, entityId: string | undefined) {
  return useQuery({
    queryKey: ["financial-statement", type, entityId],
    queryFn: () => api.get<FinancialStatement>(`/reports/${type}?entity_id=${entityId}`),
    enabled: !!entityId,
  });
}

export function useAuditLog(aggregateId?: string) {
  return useQuery({
    queryKey: ["audit-log", aggregateId],
    queryFn: () => api.get<AuditLogEntry[]>(aggregateId ? `/audit?aggregate_id=${aggregateId}` : "/audit"),
  });
}

export function useCopilotMessages(entityId: string | undefined) {
  return useQuery({
    queryKey: ["copilot-messages", entityId],
    queryFn: () => api.get<CopilotMessage[]>(`/copilot/messages?entity_id=${entityId}`),
    enabled: !!entityId,
  });
}

export function useCopilotSuggestions(entityId: string | undefined) {
  return useQuery({
    queryKey: ["copilot-suggestions", entityId],
    queryFn: () => api.get<CopilotSuggestion[]>(`/copilot/suggestions?entity_id=${entityId}`),
    enabled: !!entityId,
  });
}

export function useCopilotChat() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (data: Record<string, unknown>) => api.post<CopilotChatResponse>("/copilot/chat", data),
    onSuccess: (_data, variables) => {
      const entityId = String(variables.entity_id ?? "");
      qc.invalidateQueries({ queryKey: ["copilot-messages", entityId] });
      qc.invalidateQueries({ queryKey: ["copilot-suggestions", entityId] });
    },
  });
}

export function useUpdateCopilotSuggestion(action: "approve" | "reject") {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: ({ suggestionId }: { suggestionId: string }) => api.post<CopilotSuggestion>(`/copilot/suggestions/${suggestionId}/${action}`, {}),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["copilot-suggestions"] }),
  });
}

export function useRunPipeline(name: "ai-suggestions" | "bank-sync" | "bank-webhook" | "tax-deadlines") {
  return useMutation({
    mutationFn: (data: Record<string, unknown>) => api.post<PipelineTask>(`/pipelines/${name}`, data),
  });
}

export function usePipelineStatus(taskId: string | undefined) {
  return useQuery({
    queryKey: ["pipeline-task", taskId],
    queryFn: () => api.get<PipelineTask>(`/pipelines/tasks/${taskId}`),
    enabled: !!taskId,
    refetchInterval: (query) => {
      const status = (query.state.data as PipelineTask | undefined)?.status;
      return status && ["completed", "failed", "success"].includes(status) ? false : 2000;
    },
  });
}

export function useTaxDeadlines(entityId: string | undefined) {
  return useQuery({
    queryKey: ["tax-deadlines", entityId],
    queryFn: () => api.get<TaxDeadline[]>(`/reports/tax-deadlines?entity_id=${entityId}`),
    enabled: !!entityId,
  });
}

export function useAIUsage() {
  return useQuery({
    queryKey: ["ai-usage"],
    queryFn: () => api.get<AIUsageSummary>("/billing/usage"),
    staleTime: 60_000,
  });
}

export function useTaxFilings(entityId: string | undefined) {
  return useQuery({
    queryKey: ["tax-filings", entityId],
    queryFn: () => api.get<TaxFiling[]>(`/tax/filings?entity_id=${entityId}`),
    enabled: !!entityId,
  });
}

export function usePrepareFiling() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (data: Record<string, unknown>) => api.post<TaxFiling>("/tax/filings/prepare", data),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["tax-filings"] }),
  });
}

export function useApproveFiling() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (filingId: string) => api.post<TaxFiling>(`/tax/filings/${filingId}/approve`, {}),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["tax-filings"] }),
  });
}

export function useSubmitFiling() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (filingId: string) => api.post<TaxFiling>(`/tax/filings/${filingId}/submit`, {}),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["tax-filings"] }),
  });
}
