import { useQuery, useMutation, useQueryClient } from "@tanstack/react-query";
import { api } from "@/lib/api/client";
import type {
  JournalEntry,
  Account,
  Invoice,
  PayrollRun,
  InventoryItem,
  BankTransaction,
  TrialBalanceRow,
  AuditLogEntry,
  TaxDeadline,
  FinancialStatement,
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
    queryFn: () => api.get<Invoice[]>(`/invoices?entity_id=${entityId}`),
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

export function useInventoryItems(entityId: string | undefined) {
  return useQuery({
    queryKey: ["inventory", entityId],
    queryFn: () => api.get<InventoryItem[]>(`/inventory/items?entity_id=${entityId}`),
    enabled: !!entityId,
  });
}

export function useBankTransactions(entityId: string | undefined) {
  return useQuery({
    queryKey: ["bank-transactions", entityId],
    queryFn: () => api.get<BankTransaction[]>(`/reconciliation/transactions?entity_id=${entityId}`),
    enabled: !!entityId,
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
    queryFn: () => {
      const params = aggregateId ? `?aggregate_id=${aggregateId}` : "";
      return api.get<AuditLogEntry[]>(`/audit/${params}`.replace(/\/\?/, "?").replace(/\/$/, ""));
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
