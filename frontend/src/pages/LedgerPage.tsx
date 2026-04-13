import { useMemo, useState } from "react";
import { useModeStore } from "@/lib/stores/mode-store";
import { LedgerTable } from "@/components/pro-mode/LedgerTable";
import { JournalEntryForm } from "@/components/pro-mode/JournalEntryForm";
import { SmartTransactionCard } from "@/components/simple-mode/SmartTransactionCard";
import { useAuthStore } from "@/lib/stores/auth-store";
import { useCreateJournalEntry, useJournalEntries } from "@/lib/hooks/useApi";
import type { BankTransaction, JournalEntry } from "@/types";

export function LedgerPage() {
  const { simpleMode } = useModeStore();
  const activeEntity = useAuthStore((state) => state.activeEntity);
  const [showForm, setShowForm] = useState(false);
  const { data: entries = [], isLoading } = useJournalEntries(activeEntity?.id);
  const createEntry = useCreateJournalEntry();

  const transactions = useMemo<BankTransaction[]>(() => entries.map((entry) => ({
    id: entry.id,
    date: entry.entryDate,
    description: entry.description,
    amount: { amount: entry.lines[0]?.debit.amount ?? "0.00", currency: entry.lines[0]?.debit.currency ?? "USD" },
    category: entry.lines[0]?.accountName ?? null,
    reconciliationStatus: entry.status === "POSTED" ? "RECONCILED" : "UNMATCHED",
    matchedEntryId: entry.id,
  })), [entries]);

  async function handleCreateEntry(payload: unknown) {
    const data = payload as { date: string; description: string; reference: string; lines: Array<{ accountCode: string; debit: string; credit: string }>; };
    const debitLine = data.lines.find((line) => Number(line.debit) > 0);
    const creditLine = data.lines.find((line) => Number(line.credit) > 0);
    if (!activeEntity || !debitLine || !creditLine) return;
    await createEntry.mutateAsync({
      entity_id: activeEntity.id,
      entry_date: data.date,
      description: data.description,
      debit_account: debitLine.accountCode,
      credit_account: creditLine.accountCode,
      amount: debitLine.debit,
      currency: "USD",
      reference: data.reference || null,
    } as Partial<JournalEntry>);
    setShowForm(false);
  }

  if (simpleMode) {
    return (
      <div className="space-y-6">
        <h1 className="text-2xl font-bold text-gray-900">Your Transactions</h1>
        {isLoading ? (
          <p className="text-sm text-gray-500">Loading ledger activity...</p>
        ) : transactions.length === 0 ? (
          <p className="text-sm text-gray-500">No transactions yet. Add your first journal entry in Pro mode.</p>
        ) : (
          <div className="space-y-3">
            {transactions.map((t) => (
              <SmartTransactionCard key={t.id} transaction={t} />
            ))}
          </div>
        )}
      </div>
    );
  }

  return (
    <div className="space-y-6">
      <div className="flex items-center justify-between">
        <h1 className="text-2xl font-bold text-gray-900">General Ledger</h1>
        <button onClick={() => setShowForm(!showForm)} className="rounded-lg bg-debit-blue px-4 py-2 text-sm font-medium text-white hover:bg-debit-blue/90">{showForm ? "View Entries" : "New Journal Entry"}</button>
      </div>
      {showForm ? <JournalEntryForm onSubmit={handleCreateEntry} /> : isLoading ? <p className="text-sm text-gray-500">Loading journal entries...</p> : <LedgerTable entries={entries} />}
    </div>
  );
}
