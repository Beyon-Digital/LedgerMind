import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api } from "@/lib/api/client";
import type {
  Account,
  AIUsageSummary,
  AuditLogEntry,
  BankConnection,
  BankTransaction,
  BillingInvoiceItem,
  BillingPlan,
  CopilotChatResponse,
  CopilotMessage,
  CopilotSuggestion,
  EntityProfile,
  FinancialStatement,
  HealthSummary,
  InventoryItem,
  Invoice,
  JournalEntry,
  Member,
  OrgProfile,
  OrgSubscription,
  PayrollRun,
  Permission,
  PipelineTask,
  RolePreset,
  TaxDeadline,
  TaxFiling,
  TrialBalanceRow,
} from "@/types";

async function graphqlRequest<T>(query: string, variables: Record<string, unknown>): Promise<T> {
  const token = localStorage.getItem("ledgermind_token");
  const response = await fetch("/api/graphql", {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      ...(token ? { Authorization: `Bearer ${token}` } : {}),
    },
    body: JSON.stringify({ query, variables }),
  });
  const payload = await response.json();
  if (!response.ok || payload.errors?.length) {
    throw new Error(payload.errors?.[0]?.message ?? response.statusText);
  }
  return payload.data as T;
}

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
    mutationFn: (data: Record<string, unknown>) =>
      graphqlRequest<{ createJournalEntry: { id: string } }>(
        `mutation CreateJournalEntry($input: CreateJournalEntryInput!) { createJournalEntry(input: $input) { id } }`,
        {
          input: {
            entityId: data.entity_id,
            entryDate: data.entry_date,
            description: data.description,
            currency: data.currency,
            reference: data.reference,
            lines: [
              {
                accountCode: data.debit_account,
                debit: data.amount,
                credit: "0.00",
              },
              {
                accountCode: data.credit_account,
                debit: "0.00",
                credit: data.amount,
              },
            ],
          },
        },
      ),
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
    mutationFn: (data: Record<string, unknown>) =>
      graphqlRequest<{ createInvoice: { id: string } }>(
        `mutation CreateInvoice($input: CreateInvoiceInput!) { createInvoice(input: $input) { id } }`,
        {
          input: {
            entityId: data.entity_id,
            counterparty: data.counterparty,
            issueDate: data.issue_date,
            dueDate: data.due_date,
            currency: data.currency,
            notes: data.notes,
            lineItems: data.line_items,
          },
        },
      ),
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
    mutationFn: (data: Record<string, unknown>) =>
      graphqlRequest<{ createPayrollRun: { id: string } }>(
        `mutation CreatePayrollRun($input: CreatePayrollRunInput!) { createPayrollRun(input: $input) { id } }`,
        {
          input: {
            entityId: data.entity_id,
            period: data.period,
            employeeCount: data.employee_count,
            grossTotal: data.gross_total,
            taxWithheld: data.tax_withheld,
            currency: data.currency,
          },
        },
      ),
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
    mutationFn: (data: Record<string, unknown>) =>
      graphqlRequest<{ receiveInventory: { id: string } }>(
        `mutation ReceiveInventory($input: ReceiveInventoryInput!) { receiveInventory(input: $input) { id } }`,
        {
          input: {
            entityId: data.entity_id,
            sku: data.sku,
            name: data.name,
            quantity: data.quantity,
            unitCost: data.unit_cost,
            currency: data.currency,
          },
        },
      ),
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
    mutationFn: (data: Record<string, unknown>) =>
      graphqlRequest<{ connectBank: { id: string } }>(
        `mutation ConnectBank($input: ConnectBankInput!) { connectBank(input: $input) { id } }`,
        { input: { entityId: data.entity_id, provider: data.provider } },
      ),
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
    mutationFn: (data: Record<string, unknown>) =>
      graphqlRequest<{ prepareTaxFiling: { id: string } }>(
        `mutation PrepareTaxFiling($input: PrepareTaxFilingInput!) { prepareTaxFiling(input: $input) { id } }`,
        {
          input: {
            entityId: data.entity_id,
            periodStart: data.period_start,
            periodEnd: data.period_end,
            jurisdiction: data.jurisdiction,
          },
        },
      ),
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

// Catalog hooks
export function useCatalogCountries() {
  return useQuery({
    queryKey: ["catalog-countries"],
    queryFn: () => api.get<{ code: string; name: string }[]>("/catalog/countries"),
    staleTime: Infinity,
  });
}

export function useCatalogCurrencies() {
  return useQuery({
    queryKey: ["catalog-currencies"],
    queryFn: () => api.get<{ code: string; name: string; symbol: string }[]>("/catalog/currencies"),
    staleTime: Infinity,
  });
}

export function useCatalogJurisdictions() {
  return useQuery({
    queryKey: ["catalog-jurisdictions"],
    queryFn: () => api.get<{ code: string; name: string }[]>("/catalog/jurisdictions"),
    staleTime: Infinity,
  });
}

export function useCatalogBusinessTypes() {
  return useQuery({
    queryKey: ["catalog-business-types"],
    queryFn: () => api.get<{ code: string; name: string }[]>("/catalog/business-types"),
    staleTime: Infinity,
  });
}

export function useCatalogLegalForms() {
  return useQuery({
    queryKey: ["catalog-legal-forms"],
    queryFn: () => api.get<{ code: string; name: string }[]>("/catalog/legal-forms"),
    staleTime: Infinity,
  });
}

export function useCatalogIndustries() {
  return useQuery({
    queryKey: ["catalog-industries"],
    queryFn: () => api.get<{ code: string; name: string }[]>("/catalog/industries"),
    staleTime: Infinity,
  });
}

export function useCatalogTimezones() {
  return useQuery({
    queryKey: ["catalog-timezones"],
    queryFn: () => api.get<{ id: string; name: string }[]>("/catalog/timezones"),
    staleTime: Infinity,
  });
}

// Billing hooks
export function useBillingPlans() {
  return useQuery({
    queryKey: ["billing-plans"],
    queryFn: () => api.get<BillingPlan[]>("/billing/plans"),
    staleTime: 60000,
  });
}

export function useOrgSubscription() {
  return useQuery({
    queryKey: ["org-subscription"],
    queryFn: () => api.get<OrgSubscription | Record<string, never>>("/billing/subscription"),
  });
}

export function useBillingInvoices() {
  return useQuery({
    queryKey: ["billing-invoices"],
    queryFn: () => api.get<BillingInvoiceItem[]>("/billing/invoices"),
  });
}

export function useCheckoutSubscription() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (data: { plan_id: string; billing_interval: string }) =>
      api.post<{ checkout_url: string; order_id: string }>("/billing/subscription/checkout", data),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["org-subscription"] }),
  });
}

export function useCancelSubscription() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: () => api.post<Record<string, unknown>>("/billing/subscription/cancel", {}),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["org-subscription"] }),
  });
}

// Org hooks
export function useOrgs() {
  return useQuery({
    queryKey: ["orgs"],
    queryFn: () => api.get<OrgProfile[]>("/orgs/"),
  });
}

export function useOrgEntities(orgId: string | undefined) {
  return useQuery({
    queryKey: ["org-entities", orgId],
    queryFn: () => api.get<EntityProfile[]>(`/orgs/${orgId}/entities`),
    enabled: !!orgId,
  });
}

export function useCreateEntity(orgId: string) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (data: Record<string, unknown>) => api.post<EntityProfile>(`/orgs/${orgId}/entities`, data),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["org-entities", orgId] }),
  });
}

export function useUpdateEntity(orgId: string) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: ({ entityId, data }: { entityId: string; data: Record<string, unknown> }) =>
      api.put<EntityProfile>(`/orgs/${orgId}/entities/${entityId}`, data),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["org-entities", orgId] }),
  });
}

export function useUpdateOrg() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: ({ orgId, data }: { orgId: string; data: Record<string, unknown> }) =>
      api.put<OrgProfile>(`/orgs/${orgId}`, data),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["orgs"] }),
  });
}

// RBAC hooks
export function useRoles(orgId: string | undefined) {
  return useQuery({
    queryKey: ["roles", orgId],
    queryFn: () => api.get<RolePreset[]>(`/orgs/${orgId}/roles/`),
    enabled: !!orgId,
  });
}

export function usePermissions(orgId: string | undefined) {
  return useQuery({
    queryKey: ["permissions", orgId],
    queryFn: () => api.get<Permission[]>(`/orgs/${orgId}/roles/permissions`),
    enabled: !!orgId,
    staleTime: Infinity,
  });
}

export function useMembers(orgId: string | undefined) {
  return useQuery({
    queryKey: ["members", orgId],
    queryFn: () => api.get<Member[]>(`/orgs/${orgId}/roles/members`),
    enabled: !!orgId,
  });
}

export function useCreateRole(orgId: string) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (data: { name: string; description: string; permission_ids: string[] }) =>
      api.post<RolePreset>(`/orgs/${orgId}/roles/`, data),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["roles", orgId] }),
  });
}

export function useDeleteRole(orgId: string) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (roleId: string) => api.delete<{ status: string }>(`/orgs/${orgId}/roles/${roleId}`),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["roles", orgId] }),
  });
}

// Reports health summary
export function useHealthSummary(entityId: string | undefined) {
  return useQuery({
    queryKey: ["health-summary", entityId],
    queryFn: () => api.get<HealthSummary>(`/reports/health-summary?entity_id=${entityId}`),
    enabled: !!entityId,
  });
}
