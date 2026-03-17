"use client";

import { JournalEntryForm } from "../../../components/pro-mode/JournalEntryForm";
import { LedgerTable } from "../../../components/pro-mode/LedgerTable";
import { SmartTransactionCard } from "../../../components/simple-mode/SmartTransactionCard";
import { useModeStore } from "../../../lib/stores/mode-store";

const SAMPLE_ROWS = [
  {
    aggregate_id: "entry-1",
    entry_date: "2026-01-01",
    description: "Opening balance",
    debit_account: "10000",
    credit_account: "30000",
    amount: "1000.00",
    currency: "USD",
  },
];

export default function LedgerPage(): JSX.Element {
  const { simpleMode } = useModeStore();

  if (simpleMode) {
    return <SmartTransactionCard description="Opening balance" amount="1000.00 USD" status="Categorized" />;
  }

  return (
    <section>
      <JournalEntryForm />
      <LedgerTable rows={SAMPLE_ROWS} />
    </section>
  );
}
