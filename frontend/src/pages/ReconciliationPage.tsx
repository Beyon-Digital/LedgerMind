import { useMemo } from "react";
import { clsx } from "clsx";
import { SmartTransactionCard } from "@/components/simple-mode/SmartTransactionCard";
import { useAuthStore } from "@/lib/stores/auth-store";
import { useBankConnections, useBankTransactions, useConnectBank, useJournalEntries, useMatchBankTransaction, useReconciliationSummary, useReconcileBankTransaction, useRunPipeline } from "@/lib/hooks/useApi";
import { useModeStore } from "@/lib/stores/mode-store";

export function ReconciliationPage() {
  const { simpleMode } = useModeStore();
  const activeEntity = useAuthStore((state) => state.activeEntity);
  const { data: connections = [] } = useBankConnections(activeEntity?.id);
  const { data: transactions = [] } = useBankTransactions(activeEntity?.id);
  const { data: summary } = useReconciliationSummary(activeEntity?.id);
  const { data: journalEntries = [] } = useJournalEntries(activeEntity?.id);
  const connectBank = useConnectBank();
  const matchTransaction = useMatchBankTransaction();
  const reconcileTransaction = useReconcileBankTransaction();
  const runBankSync = useRunPipeline("bank-sync");
  const latestJournalEntry = useMemo(() => journalEntries[0]?.id, [journalEntries]);

  async function ensureBankConnection() {
    if (!activeEntity) return;
    if (connections.length === 0) {
      await connectBank.mutateAsync({ entity_id: activeEntity.id, provider: "plaid-sandbox" });
    } else {
      await runBankSync.mutateAsync({ entity_id: activeEntity.id });
    }
  }

  return (
    <div className="space-y-6">
      <div className="flex items-center justify-between">
        <h1 className="text-2xl font-bold text-gray-900">Bank Reconciliation</h1>
        <button onClick={ensureBankConnection} className="rounded-lg bg-debit-blue px-4 py-2 text-sm font-medium text-white hover:bg-debit-blue/90">
          {connections.length === 0 ? "Connect Plaid Sandbox" : "Sync Transactions"}
        </button>
      </div>

      <div className="grid grid-cols-1 gap-4 sm:grid-cols-3">
        <div className="rounded-xl border border-green-200 bg-green-50 p-4"><p className="text-sm text-green-800">Reconciled</p><p className="text-2xl font-bold text-ledger-green">{summary?.RECONCILED ?? 0}</p></div>
        <div className="rounded-xl border border-blue-200 bg-blue-50 p-4"><p className="text-sm text-blue-800">Matched</p><p className="text-2xl font-bold text-debit-blue">{summary?.MATCHED ?? 0}</p></div>
        <div className="rounded-xl border border-yellow-200 bg-yellow-50 p-4"><p className="text-sm text-yellow-800">Unmatched</p><p className="text-2xl font-bold text-yellow-600">{summary?.UNMATCHED ?? 0}</p></div>
      </div>

      {simpleMode ? (
        <div className="space-y-3">
          {transactions.map((transaction) => <SmartTransactionCard key={transaction.id} transaction={transaction} />)}
        </div>
      ) : (
        <div className="overflow-hidden rounded-xl border border-gray-200 bg-white shadow-sm">
          <table className="w-full text-sm">
            <thead>
              <tr className="border-b border-gray-200 bg-gray-50 text-left text-xs font-medium uppercase text-gray-500">
                <th className="px-4 py-3">Date</th>
                <th className="px-4 py-3">Description</th>
                <th className="px-4 py-3 text-right">Amount</th>
                <th className="px-4 py-3">Category</th>
                <th className="px-4 py-3">Status</th>
                <th className="px-4 py-3 text-right">Actions</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-gray-100">
              {transactions.map((transaction) => (
                <tr key={transaction.id} className="hover:bg-gray-50">
                  <td className="px-4 py-3 text-gray-600">{transaction.date}</td>
                  <td className="px-4 py-3 font-medium text-gray-900">{transaction.description}</td>
                  <td className={clsx("px-4 py-3 text-right font-mono", Number(transaction.amount.amount) > 0 ? "text-ledger-green" : "text-ledger-red")}>{transaction.amount.amount} {transaction.amount.currency}</td>
                  <td className="px-4 py-3 text-gray-600">{transaction.category ?? "—"}</td>
                  <td className="px-4 py-3"><span className={clsx("rounded-full px-2 py-0.5 text-xs font-medium", transaction.reconciliationStatus === "RECONCILED" ? "bg-green-100 text-green-800" : transaction.reconciliationStatus === "MATCHED" ? "bg-blue-100 text-blue-800" : "bg-yellow-100 text-yellow-800")}>{transaction.reconciliationStatus}</span></td>
                  <td className="px-4 py-3 text-right">
                    {transaction.reconciliationStatus === "UNMATCHED" && latestJournalEntry && <button onClick={() => matchTransaction.mutate({ transactionId: transaction.id, journalEntryId: latestJournalEntry, category: transaction.category ?? "Matched" })} className="text-xs font-medium text-credit-purple hover:underline">Match latest entry</button>}
                    {transaction.reconciliationStatus === "MATCHED" && <button onClick={() => reconcileTransaction.mutate(transaction.id)} className="text-xs font-medium text-ledger-green hover:underline">Reconcile</button>}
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
