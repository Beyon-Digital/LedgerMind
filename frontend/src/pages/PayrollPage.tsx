import { useState } from "react";
import { clsx } from "clsx";
import { useAuthStore } from "@/lib/stores/auth-store";
import { useCreatePayrollRun, usePayrollAction, usePayrollRuns } from "@/lib/hooks/useApi";
import type { PayrollStatus } from "@/types";

const statusBadge: Record<PayrollStatus, string> = {
  PENDING: "bg-gray-100 text-gray-800",
  PROCESSED: "bg-blue-100 text-blue-800",
  APPROVED: "bg-yellow-100 text-yellow-800",
  PAID: "bg-green-100 text-green-800",
};

export function PayrollPage() {
  const activeEntity = useAuthStore((state) => state.activeEntity);
  const { data: runs = [], isLoading } = usePayrollRuns(activeEntity?.id);
  const createRun = useCreatePayrollRun();
  const processRun = usePayrollAction("process");
  const approveRun = usePayrollAction("approve");
  const payRun = usePayrollAction("pay");
  const [form, setForm] = useState({ period: "April 2026", employeeCount: "12", grossTotal: "85000", taxWithheld: "21250" });

  async function submitRun() {
    if (!activeEntity) return;
    await createRun.mutateAsync({
      entity_id: activeEntity.id,
      period: form.period,
      employee_count: Number(form.employeeCount),
      gross_total: form.grossTotal,
      tax_withheld: form.taxWithheld,
      currency: activeEntity.baseCurrency,
    });
  }

  return (
    <div className="space-y-6">
      <div className="flex items-center justify-between">
        <h1 className="text-2xl font-bold text-gray-900">Payroll</h1>
      </div>

      <div className="grid grid-cols-1 gap-4 lg:grid-cols-4">
        <input value={form.period} onChange={(e) => setForm((prev) => ({ ...prev, period: e.target.value }))} className="rounded-lg border border-gray-300 px-3 py-2 text-sm" placeholder="Period" />
        <input value={form.employeeCount} onChange={(e) => setForm((prev) => ({ ...prev, employeeCount: e.target.value }))} className="rounded-lg border border-gray-300 px-3 py-2 text-sm" placeholder="Employees" />
        <input value={form.grossTotal} onChange={(e) => setForm((prev) => ({ ...prev, grossTotal: e.target.value }))} className="rounded-lg border border-gray-300 px-3 py-2 text-sm" placeholder="Gross total" />
        <div className="flex gap-2">
          <input value={form.taxWithheld} onChange={(e) => setForm((prev) => ({ ...prev, taxWithheld: e.target.value }))} className="flex-1 rounded-lg border border-gray-300 px-3 py-2 text-sm" placeholder="Tax withheld" />
          <button onClick={submitRun} className="rounded-lg bg-debit-blue px-4 py-2 text-sm font-medium text-white hover:bg-debit-blue/90">Create</button>
        </div>
      </div>

      <div className="overflow-hidden rounded-xl border border-gray-200 bg-white shadow-sm">
        <table className="w-full text-sm">
          <thead>
            <tr className="border-b border-gray-200 bg-gray-50 text-left text-xs font-medium uppercase text-gray-500">
              <th className="px-4 py-3">Period</th>
              <th className="px-4 py-3">Employees</th>
              <th className="px-4 py-3 text-right">Gross</th>
              <th className="px-4 py-3 text-right">Tax</th>
              <th className="px-4 py-3 text-right">Net Pay</th>
              <th className="px-4 py-3">Status</th>
              <th className="px-4 py-3 text-right">Actions</th>
            </tr>
          </thead>
          <tbody className="divide-y divide-gray-100">
            {isLoading ? (
              <tr><td className="px-4 py-6 text-sm text-gray-500" colSpan={7}>Loading payroll runs...</td></tr>
            ) : runs.length === 0 ? (
              <tr><td className="px-4 py-6 text-sm text-gray-500" colSpan={7}>No payroll runs yet.</td></tr>
            ) : runs.map((run) => (
              <tr key={run.id} className="hover:bg-gray-50">
                <td className="px-4 py-3 font-medium text-gray-900">{run.period}</td>
                <td className="px-4 py-3 text-gray-600">{run.employeeCount}</td>
                <td className="px-4 py-3 text-right font-mono">{run.grossTotal.amount}</td>
                <td className="px-4 py-3 text-right font-mono text-ledger-red">{run.taxWithheld.amount}</td>
                <td className="px-4 py-3 text-right font-mono text-ledger-green">{run.netPay.amount}</td>
                <td className="px-4 py-3"><span className={clsx("rounded-full px-2 py-0.5 text-xs font-medium", statusBadge[run.status])}>{run.status}</span></td>
                <td className="px-4 py-3 text-right">
                  <div className="flex justify-end gap-2 text-xs">
                    {run.status === "PENDING" && <button onClick={() => processRun.mutate(run.id)} className="font-medium text-debit-blue hover:underline">Process</button>}
                    {run.status === "PROCESSED" && <button onClick={() => approveRun.mutate(run.id)} className="font-medium text-yellow-700 hover:underline">Approve</button>}
                    {run.status === "APPROVED" && <button onClick={() => payRun.mutate(run.id)} className="font-medium text-ledger-green hover:underline">Pay</button>}
                  </div>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </div>
  );
}
