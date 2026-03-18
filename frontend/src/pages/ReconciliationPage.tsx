import { SmartTransactionCard } from "@/components/simple-mode/SmartTransactionCard";
import { useModeStore } from "@/lib/stores/mode-store";
import type { BankTransaction } from "@/types";
import { clsx } from "clsx";

const sampleTransactions: BankTransaction[] = [
  { id: "r1", date: "2026-03-17", description: "Payment from Client XYZ", amount: { amount: "8500.00", currency: "USD" }, category: null, reconciliationStatus: "UNMATCHED", matchedEntryId: null },
  { id: "r2", date: "2026-03-16", description: "Office Rent Payment", amount: { amount: "-3200.00", currency: "USD" }, category: "Rent", reconciliationStatus: "RECONCILED", matchedEntryId: "je-5" },
  { id: "r3", date: "2026-03-15", description: "Supplier Payment - Parts Co", amount: { amount: "-1450.00", currency: "USD" }, category: null, reconciliationStatus: "MATCHED", matchedEntryId: "je-6" },
];

export function ReconciliationPage() {
  const { simpleMode } = useModeStore();

  return (
    <div className="space-y-6">
      <h1 className="text-2xl font-bold text-gray-900">Bank Reconciliation</h1>

      <div className="grid grid-cols-1 gap-4 sm:grid-cols-3">
        <div className="rounded-xl border border-green-200 bg-green-50 p-4">
          <p className="text-sm text-green-800">Reconciled</p>
          <p className="text-2xl font-bold text-ledger-green">1</p>
        </div>
        <div className="rounded-xl border border-blue-200 bg-blue-50 p-4">
          <p className="text-sm text-blue-800">Matched</p>
          <p className="text-2xl font-bold text-debit-blue">1</p>
        </div>
        <div className="rounded-xl border border-yellow-200 bg-yellow-50 p-4">
          <p className="text-sm text-yellow-800">Unmatched</p>
          <p className="text-2xl font-bold text-yellow-600">1</p>
        </div>
      </div>

      {simpleMode ? (
        <div className="space-y-3">
          {sampleTransactions.map((t) => (
            <SmartTransactionCard key={t.id} transaction={t} />
          ))}
        </div>
      ) : (
        <div className="rounded-xl border border-gray-200 bg-white shadow-sm overflow-hidden">
          <table className="w-full text-sm">
            <thead>
              <tr className="border-b border-gray-200 bg-gray-50 text-left text-xs font-medium uppercase text-gray-500">
                <th className="px-4 py-3">Date</th>
                <th className="px-4 py-3">Description</th>
                <th className="px-4 py-3 text-right">Amount</th>
                <th className="px-4 py-3">Category</th>
                <th className="px-4 py-3">Status</th>
                <th className="px-4 py-3">Actions</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-gray-100">
              {sampleTransactions.map((t) => (
                <tr key={t.id} className="hover:bg-gray-50">
                  <td className="px-4 py-3 text-gray-600">{t.date}</td>
                  <td className="px-4 py-3 font-medium text-gray-900">{t.description}</td>
                  <td className={clsx("px-4 py-3 text-right font-mono", parseFloat(t.amount.amount) > 0 ? "text-ledger-green" : "text-ledger-red")}>
                    {t.amount.amount} {t.amount.currency}
                  </td>
                  <td className="px-4 py-3 text-gray-600">{t.category ?? "—"}</td>
                  <td className="px-4 py-3">
                    <span className={clsx("rounded-full px-2 py-0.5 text-xs font-medium",
                      t.reconciliationStatus === "RECONCILED" ? "bg-green-100 text-green-800" :
                      t.reconciliationStatus === "MATCHED" ? "bg-blue-100 text-blue-800" : "bg-yellow-100 text-yellow-800"
                    )}>
                      {t.reconciliationStatus}
                    </span>
                  </td>
                  <td className="px-4 py-3">
                    {t.reconciliationStatus === "UNMATCHED" && (
                      <button className="text-xs font-medium text-credit-purple hover:underline">Match</button>
                    )}
                    {t.reconciliationStatus === "MATCHED" && (
                      <button className="text-xs font-medium text-ledger-green hover:underline">Reconcile</button>
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}
