import { useState } from "react";
import { ChevronDown, ChevronRight, Download } from "lucide-react";
import { clsx } from "clsx";
import type { TrialBalanceRow } from "@/types";

interface TrialBalanceProps {
  rows: TrialBalanceRow[];
  periodStart?: string;
  periodEnd?: string;
  onPeriodChange?: (start: string, end: string) => void;
}

export function TrialBalance({ rows, periodStart, periodEnd, onPeriodChange }: TrialBalanceProps) {
  const [expandedTypes, setExpandedTypes] = useState<Set<string>>(new Set(["ASSET", "LIABILITY", "EQUITY", "REVENUE", "EXPENSE"]));
  const [start, setStart] = useState(periodStart ?? "");
  const [end, setEnd] = useState(periodEnd ?? "");

  function toggleType(type: string) {
    setExpandedTypes((prev) => {
      const next = new Set(prev);
      if (next.has(type)) next.delete(type); else next.add(type);
      return next;
    });
  }

  const grouped = rows.reduce<Record<string, TrialBalanceRow[]>>((acc, row) => {
    (acc[row.accountType] ??= []).push(row);
    return acc;
  }, {});

  const totalDebit = rows.reduce((s, r) => s + parseFloat(r.debit.amount), 0);
  const totalCredit = rows.reduce((s, r) => s + parseFloat(r.credit.amount), 0);

  return (
    <div className="rounded-xl border border-gray-200 bg-white shadow-sm">
      <div className="flex items-center justify-between border-b border-gray-200 px-4 py-3">
        <h3 className="text-lg font-semibold text-gray-900">Trial Balance</h3>
        <div className="flex items-center gap-2">
          <input type="date" value={start} onChange={(e) => { setStart(e.target.value); onPeriodChange?.(e.target.value, end); }}
            className="rounded border border-gray-300 px-2 py-1 text-xs" />
          <span className="text-xs text-gray-400">to</span>
          <input type="date" value={end} onChange={(e) => { setEnd(e.target.value); onPeriodChange?.(start, e.target.value); }}
            className="rounded border border-gray-300 px-2 py-1 text-xs" />
          <button className="flex items-center gap-1 rounded border border-gray-300 px-2 py-1 text-xs text-gray-600 hover:bg-gray-50">
            <Download className="h-3 w-3" /> Export
          </button>
        </div>
      </div>

      <table className="w-full text-sm">
        <thead>
          <tr className="border-b border-gray-200 bg-gray-50 text-left text-xs font-medium uppercase text-gray-500">
            <th className="px-4 py-2">Account</th>
            <th className="px-4 py-2 text-right">Debit</th>
            <th className="px-4 py-2 text-right">Credit</th>
          </tr>
        </thead>
        <tbody className="divide-y divide-gray-50">
          {(["ASSET", "LIABILITY", "EQUITY", "REVENUE", "EXPENSE"] as const).map((type) => {
            const typeRows = grouped[type] ?? [];
            const expanded = expandedTypes.has(type);
            const typeDebit = typeRows.reduce((s, r) => s + parseFloat(r.debit.amount), 0);
            const typeCredit = typeRows.reduce((s, r) => s + parseFloat(r.credit.amount), 0);
            return (
              <tr key={type} className="contents">
                <td colSpan={3} className="contents">
                  <tr
                    onClick={() => toggleType(type)}
                    className="cursor-pointer bg-gray-50/50 hover:bg-gray-100 transition-colors"
                  >
                    <td className="px-4 py-2 font-semibold text-gray-700 flex items-center gap-1">
                      {expanded ? <ChevronDown className="h-4 w-4" /> : <ChevronRight className="h-4 w-4" />}
                      {type}
                    </td>
                    <td className="px-4 py-2 text-right font-mono text-debit-blue">{typeDebit.toFixed(2)}</td>
                    <td className="px-4 py-2 text-right font-mono text-credit-purple">{typeCredit.toFixed(2)}</td>
                  </tr>
                  {expanded && typeRows.map((row) => (
                    <tr key={row.accountCode} className="hover:bg-gray-50">
                      <td className="px-4 py-1.5 pl-10 text-gray-600">
                        <span className="font-mono text-xs text-gray-400 mr-2">{row.accountCode}</span>
                        {row.accountName}
                      </td>
                      <td className="px-4 py-1.5 text-right font-mono text-debit-blue">{parseFloat(row.debit.amount) > 0 ? parseFloat(row.debit.amount).toFixed(2) : ""}</td>
                      <td className="px-4 py-1.5 text-right font-mono text-credit-purple">{parseFloat(row.credit.amount) > 0 ? parseFloat(row.credit.amount).toFixed(2) : ""}</td>
                    </tr>
                  ))}
                </td>
              </tr>
            );
          })}
        </tbody>
        <tfoot>
          <tr className="border-t-2 border-gray-300 bg-gray-50 font-bold">
            <td className="px-4 py-3 text-gray-900">Total</td>
            <td className="px-4 py-3 text-right font-mono text-debit-blue">{totalDebit.toFixed(2)}</td>
            <td className="px-4 py-3 text-right font-mono text-credit-purple">{totalCredit.toFixed(2)}</td>
          </tr>
        </tfoot>
      </table>
    </div>
  );
}
