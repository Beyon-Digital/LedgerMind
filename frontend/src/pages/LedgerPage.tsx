import { useState } from "react";
import { useModeStore } from "@/lib/stores/mode-store";
import { LedgerTable } from "@/components/pro-mode/LedgerTable";
import { JournalEntryForm } from "@/components/pro-mode/JournalEntryForm";
import { SmartTransactionCard } from "@/components/simple-mode/SmartTransactionCard";
import type { JournalEntry, BankTransaction } from "@/types";

const sampleEntries: JournalEntry[] = [
  {
    id: "1", entryDate: "2026-03-15", description: "Office supplies purchase", reference: "JE-001",
    status: "POSTED", createdBy: "user-1", entityId: "entity-1", createdAt: "2026-03-15T10:00:00Z",
    lines: [
      { accountCode: "5100", accountName: "Office Supplies", debit: { amount: "250.00", currency: "USD" }, credit: { amount: "0", currency: "USD" }, description: "" },
      { accountCode: "1000", accountName: "Cash", debit: { amount: "0", currency: "USD" }, credit: { amount: "250.00", currency: "USD" }, description: "" },
    ],
  },
  {
    id: "2", entryDate: "2026-03-16", description: "Client payment received", reference: "JE-002",
    status: "DRAFT", createdBy: "user-1", entityId: "entity-1", createdAt: "2026-03-16T14:00:00Z",
    lines: [
      { accountCode: "1000", accountName: "Cash", debit: { amount: "5000.00", currency: "USD" }, credit: { amount: "0", currency: "USD" }, description: "" },
      { accountCode: "4000", accountName: "Revenue", debit: { amount: "0", currency: "USD" }, credit: { amount: "5000.00", currency: "USD" }, description: "" },
    ],
  },
];

const sampleTransactions: BankTransaction[] = [
  { id: "t1", date: "2026-03-17", description: "Payment from Client ABC", amount: { amount: "5000.00", currency: "USD" }, category: null, reconciliationStatus: "UNMATCHED", matchedEntryId: null },
  { id: "t2", date: "2026-03-16", description: "AWS Monthly Bill", amount: { amount: "-432.10", currency: "USD" }, category: "Cloud Services", reconciliationStatus: "RECONCILED", matchedEntryId: "1" },
];

export function LedgerPage() {
  const { simpleMode } = useModeStore();
  const [showForm, setShowForm] = useState(false);

  if (simpleMode) {
    return (
      <div className="space-y-6">
        <h1 className="text-2xl font-bold text-gray-900">Your Transactions</h1>
        <div className="space-y-3">
          {sampleTransactions.map((t) => (
            <SmartTransactionCard key={t.id} transaction={t} onCategorise={(id) => console.log("Categorise", id)} />
          ))}
        </div>
      </div>
    );
  }

  return (
    <div className="space-y-6">
      <div className="flex items-center justify-between">
        <h1 className="text-2xl font-bold text-gray-900">General Ledger</h1>
        <button
          onClick={() => setShowForm(!showForm)}
          className="rounded-lg bg-debit-blue px-4 py-2 text-sm font-medium text-white hover:bg-debit-blue/90"
        >
          {showForm ? "View Entries" : "New Journal Entry"}
        </button>
      </div>
      {showForm ? <JournalEntryForm /> : <LedgerTable entries={sampleEntries} />}
    </div>
  );
}
