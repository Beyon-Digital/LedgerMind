import { useModeStore } from "@/lib/stores/mode-store";
import { TrialBalance } from "@/components/pro-mode/TrialBalance";
import { TaxReportBuilder } from "@/components/pro-mode/TaxReportBuilder";
import { ComplianceCalendar } from "@/components/shared/ComplianceCalendar";
import { FinancialChart } from "@/components/shared/FinancialChart";
import type { TrialBalanceRow, TaxDeadline } from "@/types";

const sampleTBRows: TrialBalanceRow[] = [
  { accountCode: "1000", accountName: "Cash", accountType: "ASSET", debit: { amount: "50000.00", currency: "USD" }, credit: { amount: "0", currency: "USD" } },
  { accountCode: "1200", accountName: "Accounts Receivable", accountType: "ASSET", debit: { amount: "25000.00", currency: "USD" }, credit: { amount: "0", currency: "USD" } },
  { accountCode: "2000", accountName: "Accounts Payable", accountType: "LIABILITY", debit: { amount: "0", currency: "USD" }, credit: { amount: "15000.00", currency: "USD" } },
  { accountCode: "3000", accountName: "Owner's Equity", accountType: "EQUITY", debit: { amount: "0", currency: "USD" }, credit: { amount: "30000.00", currency: "USD" } },
  { accountCode: "4000", accountName: "Revenue", accountType: "REVENUE", debit: { amount: "0", currency: "USD" }, credit: { amount: "67000.00", currency: "USD" } },
  { accountCode: "5000", accountName: "Operating Expenses", accountType: "EXPENSE", debit: { amount: "37000.00", currency: "USD" }, credit: { amount: "0", currency: "USD" } },
];

const sampleDeadlines: TaxDeadline[] = [
  { id: "td-1", name: "Q1 BAS", dueDate: "2026-04-28", jurisdiction: "AU", status: "upcoming" },
  { id: "td-2", name: "Q1 Estimated Tax", dueDate: "2026-04-15", jurisdiction: "US", status: "due_soon" },
  { id: "td-3", name: "VAT Return", dueDate: "2026-04-07", jurisdiction: "UK", status: "due_soon" },
];

export function ReportsPage() {
  const { simpleMode } = useModeStore();

  return (
    <div className="space-y-6">
      <h1 className="text-2xl font-bold text-gray-900">Reports</h1>

      {simpleMode ? (
        <>
          <div className="rounded-xl border border-gray-200 bg-white p-4 shadow-sm">
            <h3 className="text-sm font-semibold text-gray-900 mb-3">Income vs Expenses (6 months)</h3>
            <FinancialChart
              type="stacked-bar"
              data={[
                { month: "Oct", income: 42000, expenses: 28000 },
                { month: "Nov", income: 48000, expenses: 31000 },
                { month: "Dec", income: 55000, expenses: 35000 },
                { month: "Jan", income: 45000, expenses: 32000 },
                { month: "Feb", income: 52000, expenses: 34000 },
                { month: "Mar", income: 67000, expenses: 42000 },
              ]}
              xKey="month"
              yKeys={[
                { key: "income", color: "#16a34a", label: "Income" },
                { key: "expenses", color: "#dc2626", label: "Expenses" },
              ]}
            />
          </div>
          <ComplianceCalendar deadlines={sampleDeadlines} />
        </>
      ) : (
        <>
          <TrialBalance rows={sampleTBRows} />
          <TaxReportBuilder />
          <ComplianceCalendar deadlines={sampleDeadlines} />
        </>
      )}
    </div>
  );
}
