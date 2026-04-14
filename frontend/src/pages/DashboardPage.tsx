import { useMemo } from "react";
import { useModeStore } from "@/lib/stores/mode-store";
import { HealthDashboard } from "@/components/simple-mode/HealthDashboard";
import { AIAssistant } from "@/components/simple-mode/AIAssistant";
import { FinancialChart } from "@/components/shared/FinancialChart";
import { useJournalEntries } from "@/lib/hooks/useApi";
import { useAuthStore } from "@/lib/stores/auth-store";

export function DashboardPage() {
  const { simpleMode } = useModeStore();
  const activeEntity = useAuthStore((state) => state.activeEntity);
  const { data: entries = [], isLoading } = useJournalEntries(activeEntity?.id);

  const chartData = useMemo(() => {
    const grouped = new Map<string, { month: string; revenue: number; expenses: number }>();
    entries.forEach((entry) => {
      const month = new Date(entry.entryDate).toLocaleDateString(undefined, { month: "short" });
      const bucket = grouped.get(month) ?? { month, revenue: 0, expenses: 0 };
      entry.lines.forEach((line) => {
        const code = line.accountCode[0];
        if (code === "4") bucket.revenue += Number(line.credit.amount);
        if (code === "5") bucket.expenses += Number(line.debit.amount);
      });
      grouped.set(month, bucket);
    });
    return Array.from(grouped.values()).slice(-6);
  }, [entries]);

  return (
    <div className="space-y-6">
      <div>
        <h1 className="text-2xl font-bold text-gray-900">Dashboard</h1>
        <p className="text-sm text-gray-500">{simpleMode ? "Your financial overview at a glance" : "Financial operations command centre"}</p>
      </div>
      <HealthDashboard />
      <div className="grid grid-cols-1 gap-6 lg:grid-cols-2">
        <div className="rounded-xl border border-gray-200 bg-white p-4 shadow-sm">
          <h3 className="mb-3 text-sm font-semibold text-gray-900">Revenue vs Expenses</h3>
          {isLoading ? <p className="text-sm text-gray-500">Loading live ledger data...</p> : chartData.length === 0 ? <p className="text-sm text-gray-500">Create journal entries to populate dashboard analytics.</p> : <FinancialChart type="bar" data={chartData} xKey="month" yKeys={[{ key: "revenue", color: "#16a34a", label: "Revenue" }, { key: "expenses", color: "#dc2626", label: "Expenses" }]} height={250} />}
        </div>
        <div className="rounded-xl border border-gray-200 bg-white p-4 shadow-sm">
          <h3 className="mb-3 text-sm font-semibold text-gray-900">Cash Flow Trend</h3>
          {isLoading ? <p className="text-sm text-gray-500">Loading live ledger data...</p> : chartData.length === 0 ? <p className="text-sm text-gray-500">No posted activity yet.</p> : <FinancialChart type="area" data={chartData.map((d) => ({ ...d, cashFlow: d.revenue - d.expenses }))} xKey="month" yKeys={[{ key: "cashFlow", color: "#2563eb", label: "Net Cash Flow" }]} height={250} />}
        </div>
      </div>
      {simpleMode && <AIAssistant />}
    </div>
  );
}
