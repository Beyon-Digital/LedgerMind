import { useModeStore } from "@/lib/stores/mode-store";
import { HealthDashboard } from "@/components/simple-mode/HealthDashboard";
import { AIAssistant } from "@/components/simple-mode/AIAssistant";
import { FinancialChart } from "@/components/shared/FinancialChart";

const sampleRevenueData = [
  { month: "Jan", revenue: 45000, expenses: 32000 },
  { month: "Feb", revenue: 52000, expenses: 34000 },
  { month: "Mar", revenue: 48000, expenses: 31000 },
  { month: "Apr", revenue: 61000, expenses: 38000 },
  { month: "May", revenue: 55000, expenses: 36000 },
  { month: "Jun", revenue: 67000, expenses: 42000 },
];

export function DashboardPage() {
  const { simpleMode } = useModeStore();

  return (
    <div className="space-y-6">
      <div>
        <h1 className="text-2xl font-bold text-gray-900">Dashboard</h1>
        <p className="text-sm text-gray-500">
          {simpleMode ? "Your financial overview at a glance" : "Financial operations command centre"}
        </p>
      </div>

      <HealthDashboard />

      <div className="grid grid-cols-1 gap-6 lg:grid-cols-2">
        <div className="rounded-xl border border-gray-200 bg-white p-4 shadow-sm">
          <h3 className="text-sm font-semibold text-gray-900 mb-3">Revenue vs Expenses</h3>
          <FinancialChart
            type="bar"
            data={sampleRevenueData}
            xKey="month"
            yKeys={[
              { key: "revenue", color: "#16a34a", label: "Revenue" },
              { key: "expenses", color: "#dc2626", label: "Expenses" },
            ]}
            height={250}
          />
        </div>
        <div className="rounded-xl border border-gray-200 bg-white p-4 shadow-sm">
          <h3 className="text-sm font-semibold text-gray-900 mb-3">Cash Flow Trend</h3>
          <FinancialChart
            type="area"
            data={sampleRevenueData.map((d) => ({ ...d, cashFlow: d.revenue - d.expenses }))}
            xKey="month"
            yKeys={[{ key: "cashFlow", color: "#2563eb", label: "Net Cash Flow" }]}
            height={250}
          />
        </div>
      </div>

      {simpleMode && <AIAssistant />}
    </div>
  );
}
