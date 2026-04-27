import { useMemo, useState } from "react";
import { Download, FileText } from "lucide-react";
import { useModeStore } from "@/lib/stores/mode-store";
import { useAuthStore } from "@/lib/stores/auth-store";
import { TrialBalance } from "@/components/pro-mode/TrialBalance";
import { TaxReportBuilder } from "@/components/pro-mode/TaxReportBuilder";
import { ComplianceCalendar } from "@/components/shared/ComplianceCalendar";
import { FinancialChart } from "@/components/shared/FinancialChart";
import {
  useAccounts,
  useFinancialStatement,
  useJournalEntries,
  useTaxDeadlines,
  useTrialBalance,
} from "@/lib/hooks/useApi";

function toCurrency(amount: string | number, currency = "USD") {
  const value = typeof amount === "number" ? amount : Number(amount || 0);
  return new Intl.NumberFormat(undefined, { style: "currency", currency }).format(value);
}

function downloadTextFile(filename: string, content: string, mimeType = "text/plain") {
  const blob = new Blob([content], { type: mimeType });
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = filename;
  document.body.appendChild(link);
  link.click();
  link.remove();
  URL.revokeObjectURL(url);
}

export function ReportsPage() {
  const { simpleMode } = useModeStore();
  const activeEntity = useAuthStore((state) => state.activeEntity);

  const [period, setPeriod] = useState({ start: "", end: "" });
  const [selectedAccount, setSelectedAccount] = useState<string>("all");

  const trialBalance = useTrialBalance(activeEntity?.id, period.start || undefined, period.end || undefined);
  const incomeStatement = useFinancialStatement("income-statement", activeEntity?.id);
  const balanceSheet = useFinancialStatement("balance-sheet", activeEntity?.id);
  const taxDeadlines = useTaxDeadlines(activeEntity?.id);
  const accounts = useAccounts(activeEntity?.id);
  const journalEntries = useJournalEntries(activeEntity?.id);

  const chartData = useMemo(() => {
    if (!incomeStatement.data?.sections?.length) return [];
    return incomeStatement.data.sections.map((section) => ({
      section: section.title,
      amount: Number(section.total.amount),
    }));
  }, [incomeStatement.data]);

  const filteredEntries = useMemo(() => {
    const entries = journalEntries.data ?? [];
    if (selectedAccount === "all") return entries;
    return entries.filter((entry) => entry.lines.some((line) => line.accountCode === selectedAccount));
  }, [journalEntries.data, selectedAccount]);

  const loading =
    trialBalance.isLoading ||
    incomeStatement.isLoading ||
    balanceSheet.isLoading ||
    taxDeadlines.isLoading ||
    accounts.isLoading ||
    journalEntries.isLoading;

  const errorMessage =
    (trialBalance.error as Error | null)?.message ||
    (incomeStatement.error as Error | null)?.message ||
    (balanceSheet.error as Error | null)?.message ||
    (taxDeadlines.error as Error | null)?.message ||
    (accounts.error as Error | null)?.message ||
    (journalEntries.error as Error | null)?.message;

  function exportTrialBalanceCsv() {
    const rows = trialBalance.data ?? [];
    if (rows.length === 0) return;
    const csv = [
      ["Account Code", "Account Name", "Type", "Debit", "Credit"].join(","),
      ...rows.map((row) =>
        [row.accountCode, row.accountName, row.accountType, row.debit.amount, row.credit.amount].join(","),
      ),
    ].join("\n");
    downloadTextFile("trial-balance.csv", csv, "text/csv");
  }

  function exportStatementsSnapshot() {
    const snapshot = {
      entity: activeEntity?.name,
      generatedAt: new Date().toISOString(),
      incomeStatement: incomeStatement.data,
      balanceSheet: balanceSheet.data,
      taxDeadlines: taxDeadlines.data,
    };
    downloadTextFile("reports-snapshot.json", JSON.stringify(snapshot, null, 2), "application/json");
  }

  if (!activeEntity) {
    return <p className="text-sm text-gray-500">Select an entity to view reports.</p>;
  }

  if (loading) {
    return (
      <div className="space-y-3">
        <h1 className="text-2xl font-bold text-gray-900">Reports</h1>
        <p className="text-sm text-gray-500">Loading reports data...</p>
      </div>
    );
  }

  if (errorMessage) {
    return (
      <div className="space-y-3">
        <h1 className="text-2xl font-bold text-gray-900">Reports</h1>
        <p className="text-sm text-red-600">Could not load reports: {errorMessage}</p>
      </div>
    );
  }

  const hasNoData =
    (trialBalance.data?.length ?? 0) === 0 &&
    (incomeStatement.data?.sections?.length ?? 0) === 0 &&
    (taxDeadlines.data?.length ?? 0) === 0;

  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <h1 className="text-2xl font-bold text-gray-900">Reports</h1>
        <div className="flex gap-2">
          <button
            onClick={exportTrialBalanceCsv}
            disabled={(trialBalance.data?.length ?? 0) === 0}
            className="inline-flex items-center gap-1 rounded-lg border border-gray-300 px-3 py-2 text-sm text-gray-700 hover:bg-gray-50 disabled:opacity-50"
          >
            <Download className="h-4 w-4" /> Export Trial Balance
          </button>
          <button
            onClick={exportStatementsSnapshot}
            className="inline-flex items-center gap-1 rounded-lg bg-debit-blue px-3 py-2 text-sm font-medium text-white hover:bg-debit-blue/90"
          >
            <FileText className="h-4 w-4" /> Export Snapshot
          </button>
        </div>
      </div>

      {hasNoData ? (
        <p className="rounded-lg border border-dashed border-gray-300 bg-white p-6 text-sm text-gray-500">
          No report data yet. Post journal entries or sync data sources to generate financial reports.
        </p>
      ) : null}

      {simpleMode ? (
        <>
          <div className="rounded-xl border border-gray-200 bg-white p-4 shadow-sm">
            <h3 className="mb-3 text-sm font-semibold text-gray-900">Income Statement by Section</h3>
            {chartData.length === 0 ? (
              <p className="text-sm text-gray-500">No financial statement data available.</p>
            ) : (
              <FinancialChart
                type="bar"
                data={chartData}
                xKey="section"
                yKeys={[{ key: "amount", color: "#2563eb", label: "Amount" }]}
              />
            )}
          </div>
          <ComplianceCalendar deadlines={taxDeadlines.data ?? []} />
        </>
      ) : (
        <>
          <TrialBalance
            rows={trialBalance.data ?? []}
            periodStart={period.start}
            periodEnd={period.end}
            onPeriodChange={(start, end) => setPeriod({ start, end })}
          />
          <TaxReportBuilder />
          <ComplianceCalendar deadlines={taxDeadlines.data ?? []} />

          <div className="grid gap-4 lg:grid-cols-2">
            <div className="rounded-xl border border-gray-200 bg-white p-4 shadow-sm">
              <h3 className="mb-2 text-sm font-semibold text-gray-900">Financial Statements</h3>
              {[incomeStatement.data, balanceSheet.data].filter(Boolean).map((statement) => (
                <div key={statement!.title} className="mb-3 rounded-lg border border-gray-100 p-3">
                  <p className="text-sm font-medium text-gray-900">{statement!.title}</p>
                  <p className="text-xs text-gray-500">
                    {statement!.periodStart} → {statement!.periodEnd}
                  </p>
                  <ul className="mt-2 space-y-1 text-xs text-gray-700">
                    {statement!.sections.slice(0, 3).map((section) => (
                      <li key={section.title} className="flex justify-between">
                        <span>{section.title}</span>
                        <span>{toCurrency(section.total.amount)}</span>
                      </li>
                    ))}
                  </ul>
                </div>
              ))}
            </div>

            <div className="rounded-xl border border-gray-200 bg-white p-4 shadow-sm">
              <h3 className="mb-2 text-sm font-semibold text-gray-900">Account & Journal Drill-down</h3>
              <select
                value={selectedAccount}
                onChange={(e) => setSelectedAccount(e.target.value)}
                className="mb-3 w-full rounded border border-gray-300 px-2 py-1.5 text-sm"
              >
                <option value="all">All accounts</option>
                {(accounts.data ?? []).map((account) => (
                  <option key={account.code} value={account.code}>
                    {account.code} — {account.name}
                  </option>
                ))}
              </select>
              <div className="space-y-2">
                {filteredEntries.slice(0, 8).map((entry) => (
                  <div key={entry.id} className="rounded border border-gray-100 p-2 text-xs">
                    <p className="font-medium text-gray-900">{entry.description}</p>
                    <p className="text-gray-500">{entry.entryDate} · {entry.status}</p>
                  </div>
                ))}
                {filteredEntries.length === 0 ? (
                  <p className="text-xs text-gray-500">No journal entries found for this account.</p>
                ) : null}
              </div>
            </div>
          </div>
        </>
      )}
    </div>
  );
}
