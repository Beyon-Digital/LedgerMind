import { clsx } from "clsx";
import { FileText } from "lucide-react";
import type { JournalEntry, JournalEntryStatus } from "@/types";

interface LedgerTableProps {
  entries: JournalEntry[];
  onSelect?: (entry: JournalEntry) => void;
  onPost?: (id: string) => void;
  onVoid?: (id: string) => void;
}

const statusBadge: Record<JournalEntryStatus, string> = {
  DRAFT: "bg-yellow-100 text-yellow-800",
  POSTED: "bg-green-100 text-green-800",
  VOIDED: "bg-red-100 text-red-800",
};

export function LedgerTable({ entries, onSelect, onPost, onVoid }: LedgerTableProps) {
  return (
    <div className="overflow-x-auto rounded-lg border border-gray-200 bg-white">
      <table className="w-full text-sm">
        <thead>
          <tr className="border-b border-gray-200 bg-gray-50 text-left text-xs font-medium uppercase text-gray-500">
            <th className="px-4 py-3">Date</th>
            <th className="px-4 py-3">Reference</th>
            <th className="px-4 py-3">Description</th>
            <th className="px-4 py-3 text-right">Debit</th>
            <th className="px-4 py-3 text-right">Credit</th>
            <th className="px-4 py-3">Status</th>
            <th className="px-4 py-3">Actions</th>
          </tr>
        </thead>
        <tbody className="divide-y divide-gray-100">
          {entries.length === 0 && (
            <tr>
              <td colSpan={7} className="px-4 py-12 text-center">
                <FileText className="mx-auto h-8 w-8 text-gray-300" />
                <p className="mt-2 text-sm font-medium text-gray-900">No journal entries found</p>
                <p className="mt-1 text-sm text-gray-500">Get started by creating a new journal entry.</p>
              </td>
            </tr>
          )}
          {entries.map((entry) => {
            const totalDebit = entry.lines.reduce((s, l) => s + parseFloat(l.debit.amount), 0);
            const totalCredit = entry.lines.reduce((s, l) => s + parseFloat(l.credit.amount), 0);
            return (
              <tr
                key={entry.id}
                onClick={() => onSelect?.(entry)}
                className="cursor-pointer hover:bg-gray-50 transition-colors"
              >
                <td className="px-4 py-3 text-gray-600">{entry.entryDate}</td>
                <td className="px-4 py-3 font-mono text-xs text-gray-500">{entry.reference ?? "—"}</td>
                <td className="px-4 py-3 font-medium text-gray-900">{entry.description}</td>
                <td className="px-4 py-3 text-right font-mono text-debit-blue">{totalDebit.toFixed(2)}</td>
                <td className="px-4 py-3 text-right font-mono text-credit-purple">{totalCredit.toFixed(2)}</td>
                <td className="px-4 py-3">
                  <span className={clsx("rounded-full px-2 py-0.5 text-xs font-medium", statusBadge[entry.status])}>
                    {entry.status}
                  </span>
                </td>
                <td className="px-4 py-3">
                  <div className="flex gap-1" onClick={(e) => e.stopPropagation()}>
                    {entry.status === "DRAFT" && onPost && (
                      <button
                        type="button"
                        onClick={() => onPost(entry.id)}
                        className="rounded px-2 py-1 text-xs font-medium text-ledger-green hover:bg-green-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ledger-green"
                      >
                        Post
                      </button>
                    )}
                    {entry.status === "DRAFT" && onVoid && (
                      <button
                        type="button"
                        onClick={() => {
                          if (window.confirm("Are you sure you want to void this journal entry? This action cannot be undone.")) {
                            onVoid(entry.id);
                          }
                        }}
                        className="rounded px-2 py-1 text-xs font-medium text-ledger-red hover:bg-red-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ledger-red"
                      >
                        Void
                      </button>
                    )}
                  </div>
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}
