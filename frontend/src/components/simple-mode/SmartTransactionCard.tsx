import { clsx } from "clsx";
import type { BankTransaction } from "@/types";
import { ArrowUpRight, ArrowDownLeft, Tag } from "lucide-react";

interface SmartTransactionCardProps {
  transaction: BankTransaction;
  onCategorise?: (id: string) => void;
}

export function SmartTransactionCard({ transaction, onCategorise }: SmartTransactionCardProps) {
  const isInflow = parseFloat(transaction.amount.amount) > 0;
  const statusColor = {
    UNMATCHED: "bg-yellow-100 text-yellow-800",
    MATCHED: "bg-blue-100 text-blue-800",
    RECONCILED: "bg-green-100 text-green-800",
  }[transaction.reconciliationStatus];

  return (
    <div className="rounded-lg border border-gray-200 bg-white p-4 hover:shadow-sm transition-shadow">
      <div className="flex items-start justify-between">
        <div className="flex items-center gap-3">
          <div className={clsx("flex h-10 w-10 items-center justify-center rounded-full", isInflow ? "bg-green-100" : "bg-red-100")}>
            {isInflow ? (
              <ArrowDownLeft className="h-5 w-5 text-ledger-green" />
            ) : (
              <ArrowUpRight className="h-5 w-5 text-ledger-red" />
            )}
          </div>
          <div>
            <p className="text-sm font-medium text-gray-900">{transaction.description}</p>
            <p className="text-xs text-gray-500">{new Date(transaction.date).toLocaleDateString()}</p>
          </div>
        </div>
        <div className="text-right">
          <p className={clsx("text-sm font-semibold", isInflow ? "text-ledger-green" : "text-ledger-red")}>
            {isInflow ? "+" : ""}{transaction.amount.amount} {transaction.amount.currency}
          </p>
          <span className={clsx("mt-1 inline-block rounded-full px-2 py-0.5 text-xs font-medium", statusColor)}>
            {transaction.reconciliationStatus.toLowerCase()}
          </span>
        </div>
      </div>
      {!transaction.category && onCategorise && (
        <button
          onClick={() => onCategorise(transaction.id)}
          className="mt-3 flex items-center gap-1 text-xs font-medium text-credit-purple hover:underline"
        >
          <Tag className="h-3 w-3" /> Categorise with AI
        </button>
      )}
      {transaction.category && (
        <p className="mt-2 text-xs text-gray-500">
          <Tag className="inline h-3 w-3 mr-1" />{transaction.category}
        </p>
      )}
    </div>
  );
}
