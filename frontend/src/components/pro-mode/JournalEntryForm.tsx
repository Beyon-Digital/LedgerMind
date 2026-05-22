import { useState } from "react";
import { Plus, Trash2, AlertCircle, Check, Users, Loader2 } from "lucide-react";
import { clsx } from "clsx";
import { useCollaborativeState } from "@/lib/collaboration/useCollaborativeState";

interface FormLine {
  accountCode: string;
  description: string;
  debit: string;
  credit: string;
}

interface JournalDraftState {
  date: string;
  description: string;
  reference: string;
  lines: FormLine[];
}

export function JournalEntryForm({ onSubmit }: { onSubmit?: (data: unknown) => void | Promise<void> }) {
  const [isSubmitting, setIsSubmitting] = useState(false);
  const { state, setState, connection } = useCollaborativeState<JournalDraftState>(
    "ledger-draft-room",
    {
      date: new Date().toISOString().split("T")[0],
      description: "",
      reference: "",
      lines: [
        { accountCode: "", description: "", debit: "", credit: "" },
        { accountCode: "", description: "", debit: "", credit: "" },
      ],
    },
  );

  function addLine() {
    setState((prev) => ({ ...prev, lines: [...prev.lines, { accountCode: "", description: "", debit: "", credit: "" }] }));
  }

  function removeLine(index: number) {
    if (state.lines.length <= 2) return;
    setState((prev) => ({ ...prev, lines: prev.lines.filter((_, i) => i !== index) }));
  }

  function updateLine(index: number, field: keyof FormLine, value: string) {
    setState((prev) => ({
      ...prev,
      lines: prev.lines.map((line, lineIndex) => {
        if (lineIndex !== index) return line;
        const updated = { ...line, [field]: value };
        if (field === "debit" && value) updated.credit = "";
        if (field === "credit" && value) updated.debit = "";
        return updated;
      }),
    }));
  }

  const totalDebit = state.lines.reduce((sum, line) => sum + Number(line.debit || 0), 0);
  const totalCredit = state.lines.reduce((sum, line) => sum + Number(line.credit || 0), 0);
  const isBalanced = Math.abs(totalDebit - totalCredit) < 0.005 && totalDebit > 0;

  async function handleSubmit(e: React.FormEvent) {
    e.preventDefault();
    if (!isBalanced || isSubmitting) return;

    setIsSubmitting(true);
    try {
      await onSubmit?.({ date: state.date, description: state.description, reference: state.reference, lines: state.lines });
    } finally {
      setIsSubmitting(false);
    }
  }

  return (
    <form onSubmit={handleSubmit} className="rounded-xl border border-gray-200 bg-white p-6 shadow-sm">
      <div className="mb-4 flex items-center justify-between gap-4">
        <h3 className="text-lg font-semibold text-gray-900">New Journal Entry</h3>
        <div className="flex items-center gap-2 rounded-full bg-gray-100 px-3 py-1 text-xs text-gray-600">
          <Users className="h-3.5 w-3.5" />
          {connection.status === "connected" ? `${connection.presence} collaborator${connection.presence === 1 ? "" : "s"}` : "Collaboration offline"}
        </div>
      </div>

      <div className="mb-6 grid grid-cols-1 gap-4 sm:grid-cols-3">
        <div>
          <label className="mb-1 block text-sm font-medium text-gray-700">Date</label>
          <input type="date" value={state.date} onChange={(e) => setState((prev) => ({ ...prev, date: e.target.value }))} className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm focus:border-debit-blue focus:outline-none focus:ring-1 focus:ring-debit-blue" />
        </div>
        <div>
          <label className="mb-1 block text-sm font-medium text-gray-700">Description</label>
          <input value={state.description} onChange={(e) => setState((prev) => ({ ...prev, description: e.target.value }))} placeholder="Transaction description" className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm focus:border-debit-blue focus:outline-none focus:ring-1 focus:ring-debit-blue" />
        </div>
        <div>
          <label className="mb-1 block text-sm font-medium text-gray-700">Reference</label>
          <input value={state.reference} onChange={(e) => setState((prev) => ({ ...prev, reference: e.target.value }))} placeholder="Optional ref #" className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm focus:border-debit-blue focus:outline-none focus:ring-1 focus:ring-debit-blue" />
        </div>
      </div>

      <div className="mb-4">
        <div className="mb-2 grid grid-cols-[1fr_1fr_120px_120px_40px] gap-2 text-xs font-medium uppercase text-gray-500">
          <span>Account</span>
          <span>Description</span>
          <span className="text-right">Debit</span>
          <span className="text-right">Credit</span>
          <span />
        </div>
        {state.lines.map((line, index) => (
          <div key={index} className="mb-2 grid grid-cols-[1fr_1fr_120px_120px_40px] gap-2">
            <input value={line.accountCode} onChange={(e) => updateLine(index, "accountCode", e.target.value)} placeholder="Account code" className="rounded border border-gray-300 px-2 py-1.5 text-sm focus:border-debit-blue focus:outline-none" />
            <input value={line.description} onChange={(e) => updateLine(index, "description", e.target.value)} placeholder="Line description" className="rounded border border-gray-300 px-2 py-1.5 text-sm focus:border-debit-blue focus:outline-none" />
            <input value={line.debit} onChange={(e) => updateLine(index, "debit", e.target.value)} type="number" step="0.01" placeholder="0.00" className="rounded border border-gray-300 px-2 py-1.5 text-right font-mono text-sm text-debit-blue focus:border-debit-blue focus:outline-none" />
            <input value={line.credit} onChange={(e) => updateLine(index, "credit", e.target.value)} type="number" step="0.01" placeholder="0.00" className="rounded border border-gray-300 px-2 py-1.5 text-right font-mono text-sm text-credit-purple focus:border-credit-purple focus:outline-none" />
            <button type="button" onClick={() => removeLine(index)} disabled={state.lines.length <= 2} className="p-1.5 rounded-lg text-gray-400 hover:text-ledger-red disabled:opacity-30 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ledger-red" aria-label="Remove line item" title="Remove line item">
              <Trash2 className="h-4 w-4" />
            </button>
          </div>
        ))}
      </div>

      <button type="button" onClick={addLine} className="mb-4 flex items-center gap-1 text-sm font-medium text-debit-blue hover:underline">
        <Plus className="h-4 w-4" /> Add line
      </button>

      <div className={clsx("mb-4 flex items-center justify-between rounded-lg px-4 py-3", isBalanced ? "bg-green-50" : "bg-red-50")}>
        <div className="flex items-center gap-2">
          {isBalanced ? <Check className="h-4 w-4 text-ledger-green" /> : <AlertCircle className="h-4 w-4 text-ledger-red" />}
          <span className={clsx("text-sm font-medium", isBalanced ? "text-green-800" : "text-red-800")}>
            {isBalanced ? "Entry is balanced" : `Out of balance by ${Math.abs(totalDebit - totalCredit).toFixed(2)}`}
          </span>
        </div>
        <div className="text-sm font-mono">
          <span className="text-debit-blue">Dr {totalDebit.toFixed(2)}</span>
          <span className="mx-2 text-gray-400">/</span>
          <span className="text-credit-purple">Cr {totalCredit.toFixed(2)}</span>
        </div>
      </div>

      <div className="flex justify-end gap-2">
        <button type="button" className="rounded-lg border border-gray-300 px-4 py-2 text-sm font-medium text-gray-700 hover:bg-gray-50">
          Save as Draft
        </button>
        <button
          type="submit"
          disabled={!isBalanced || isSubmitting}
          title={!isBalanced ? "Debits must equal credits to post entry" : ""}
          className="inline-flex items-center gap-2 rounded-lg bg-ledger-green px-4 py-2 text-sm font-medium text-white hover:bg-ledger-green/90 disabled:cursor-not-allowed disabled:opacity-50"
        >
          {isSubmitting ? (
            <>
              <Loader2 className="h-4 w-4 animate-spin" />
              Posting...
            </>
          ) : (
            "Post Entry"
          )}
        </button>
      </div>
    </form>
  );
}
