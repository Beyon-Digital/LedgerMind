import { useModeStore } from "@/lib/stores/mode-store";
import { clsx } from "clsx";
import type { PayrollRun, PayrollStatus } from "@/types";

const statusBadge: Record<PayrollStatus, string> = {
  PENDING: "bg-gray-100 text-gray-800",
  PROCESSED: "bg-blue-100 text-blue-800",
  APPROVED: "bg-yellow-100 text-yellow-800",
  PAID: "bg-green-100 text-green-800",
};

const sampleRuns: PayrollRun[] = [
  { id: "pr-1", period: "March 2026", employeeCount: 12, grossTotal: { amount: "85000.00", currency: "USD" }, taxWithheld: { amount: "21250.00", currency: "USD" }, netPay: { amount: "63750.00", currency: "USD" }, status: "PENDING", entityId: "entity-1" },
  { id: "pr-2", period: "February 2026", employeeCount: 12, grossTotal: { amount: "82000.00", currency: "USD" }, taxWithheld: { amount: "20500.00", currency: "USD" }, netPay: { amount: "61500.00", currency: "USD" }, status: "PAID", entityId: "entity-1" },
];

export function PayrollPage() {
  const { simpleMode } = useModeStore();

  return (
    <div className="space-y-6">
      <div className="flex items-center justify-between">
        <h1 className="text-2xl font-bold text-gray-900">Payroll</h1>
        <button className="rounded-lg bg-debit-blue px-4 py-2 text-sm font-medium text-white hover:bg-debit-blue/90">
          New Payroll Run
        </button>
      </div>

      {simpleMode && (
        <div className="grid grid-cols-1 gap-4 sm:grid-cols-3">
          <div className="rounded-xl border border-gray-200 bg-white p-4">
            <p className="text-sm text-gray-500">Total Employees</p>
            <p className="text-2xl font-bold text-gray-900">12</p>
          </div>
          <div className="rounded-xl border border-gray-200 bg-white p-4">
            <p className="text-sm text-gray-500">Monthly Payroll</p>
            <p className="text-2xl font-bold text-debit-blue">$85,000</p>
          </div>
          <div className="rounded-xl border border-gray-200 bg-white p-4">
            <p className="text-sm text-gray-500">Tax Withheld</p>
            <p className="text-2xl font-bold text-ledger-red">$21,250</p>
          </div>
        </div>
      )}

      <div className="rounded-xl border border-gray-200 bg-white shadow-sm overflow-hidden">
        <table className="w-full text-sm">
          <thead>
            <tr className="border-b border-gray-200 bg-gray-50 text-left text-xs font-medium uppercase text-gray-500">
              <th className="px-4 py-3">Period</th>
              <th className="px-4 py-3">Employees</th>
              <th className="px-4 py-3 text-right">Gross</th>
              <th className="px-4 py-3 text-right">Tax</th>
              <th className="px-4 py-3 text-right">Net Pay</th>
              <th className="px-4 py-3">Status</th>
            </tr>
          </thead>
          <tbody className="divide-y divide-gray-100">
            {sampleRuns.map((run) => (
              <tr key={run.id} className="hover:bg-gray-50">
                <td className="px-4 py-3 font-medium text-gray-900">{run.period}</td>
                <td className="px-4 py-3 text-gray-600">{run.employeeCount}</td>
                <td className="px-4 py-3 text-right font-mono">{run.grossTotal.amount}</td>
                <td className="px-4 py-3 text-right font-mono text-ledger-red">{run.taxWithheld.amount}</td>
                <td className="px-4 py-3 text-right font-mono text-ledger-green">{run.netPay.amount}</td>
                <td className="px-4 py-3">
                  <span className={clsx("rounded-full px-2 py-0.5 text-xs font-medium", statusBadge[run.status])}>
                    {run.status}
                  </span>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </div>
  );
}
