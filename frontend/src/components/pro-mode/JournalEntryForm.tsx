import { useState } from "react";
import { Plus, Trash2, AlertCircle, Check } from "lucide-react";
import { clsx } from "clsx";

interface FormLine {
  accountCode: string;
  description: string;
  debit: string;
  credit: string;
}

export function JournalEntryForm({ onSubmit }: { onSubmit?: (data: unknown) => void }) {
  const [date, setDate] = useState(new Date().toISOString().split("T")[0]);
  const [description, setDescription] = useState("");
  const [reference, setReference] = useState("");
  const [lines, setLines] = useState<FormLine[]>([
    { accountCode: "", description: "", debit: "", credit: "" },
    { accountCode: "", description: "", debit: "", credit: "" },
  ]);

  function addLine() {
    setLines((prev) => [...prev, { accountCode: "", description: "", debit: "", credit: "" }]);
  }

  function removeLine(index: number) {
    if (lines.length <= 2) return;
    setLines((prev) => prev.filter((_, i) => i !== index));
  }

  function updateLine(index: number, field: keyof FormLine, value: string) {
    setLines((prev) =>
      prev.map((l, i) => {
        if (i !== index) return l;
        const updated = { ...l, [field]: value };
        // Clear the opposite side when entering a value
        if (field === "debit" && value) updated.credit = "";
        if (field === "credit" && value) updated.debit = "";
        return updated;
      }),
    );
  }

  const totalDebit = lines.reduce((s, l) => s + parseFloat(l.debit || "0"), 0);
  const totalCredit = lines.reduce((s, l) => s + parseFloat(l.credit || "0"), 0);
  const isBalanced = Math.abs(totalDebit - totalCredit) < 0.005 && totalDebit > 0;

  function handleSubmit(e: React.FormEvent) {
    e.preventDefault();
    if (!isBalanced) return;
    onSubmit?.({ date, description, reference, lines });
  }

  return (
    <form onSubmit={handleSubmit} className="rounded-xl border border-gray-200 bg-white p-6 shadow-sm">
      <h3 className="text-lg font-semibold text-gray-900 mb-4">New Journal Entry</h3>

      <div className="grid grid-cols-1 gap-4 sm:grid-cols-3 mb-6">
        <div>
          <label className="block text-sm font-medium text-gray-700 mb-1">Date</label>
          <input type="date" value={date} onChange={(e) => setDate(e.target.value)}
            className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm focus:border-debit-blue focus:outline-none focus:ring-1 focus:ring-debit-blue" />
        </div>
        <div>
          <label className="block text-sm font-medium text-gray-700 mb-1">Description</label>
          <input value={description} onChange={(e) => setDescription(e.target.value)} placeholder="Transaction description"
            className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm focus:border-debit-blue focus:outline-none focus:ring-1 focus:ring-debit-blue" />
        </div>
        <div>
          <label className="block text-sm font-medium text-gray-700 mb-1">Reference</label>
          <input value={reference} onChange={(e) => setReference(e.target.value)} placeholder="Optional ref #"
            className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm focus:border-debit-blue focus:outline-none focus:ring-1 focus:ring-debit-blue" />
        </div>
      </div>

      {/* Lines */}
      <div className="mb-4">
        <div className="grid grid-cols-[1fr_1fr_120px_120px_40px] gap-2 mb-2 text-xs font-medium uppercase text-gray-500">
          <span>Account</span><span>Description</span><span className="text-right">Debit</span><span className="text-right">Credit</span><span />
        </div>
        {lines.map((line, i) => (
          <div key={i} className="grid grid-cols-[1fr_1fr_120px_120px_40px] gap-2 mb-2">
            <input value={line.accountCode} onChange={(e) => updateLine(i, "accountCode", e.target.value)} placeholder="Account code"
              className="rounded border border-gray-300 px-2 py-1.5 text-sm focus:border-debit-blue focus:outline-none" />
            <input value={line.description} onChange={(e) => updateLine(i, "description", e.target.value)} placeholder="Line description"
              className="rounded border border-gray-300 px-2 py-1.5 text-sm focus:border-debit-blue focus:outline-none" />
            <input value={line.debit} onChange={(e) => updateLine(i, "debit", e.target.value)} type="number" step="0.01" placeholder="0.00"
              className="rounded border border-gray-300 px-2 py-1.5 text-sm text-right font-mono text-debit-blue focus:border-debit-blue focus:outline-none" />
            <input value={line.credit} onChange={(e) => updateLine(i, "credit", e.target.value)} type="number" step="0.01" placeholder="0.00"
              className="rounded border border-gray-300 px-2 py-1.5 text-sm text-right font-mono text-credit-purple focus:border-credit-purple focus:outline-none" />
            <button type="button" onClick={() => removeLine(i)} disabled={lines.length <= 2} className="p-1.5 text-gray-400 hover:text-ledger-red disabled:opacity-30">
              <Trash2 className="h-4 w-4" />
            </button>
          </div>
        ))}
      </div>

      <button type="button" onClick={addLine} className="flex items-center gap-1 text-sm font-medium text-debit-blue hover:underline mb-4">
        <Plus className="h-4 w-4" /> Add line
      </button>

      {/* Balance check */}
      <div className={clsx("flex items-center justify-between rounded-lg px-4 py-3 mb-4", isBalanced ? "bg-green-50" : "bg-red-50")}>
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
        <button type="submit" disabled={!isBalanced}
          className="rounded-lg bg-ledger-green px-4 py-2 text-sm font-medium text-white hover:bg-ledger-green/90 disabled:opacity-50">
          Post Entry
        </button>
      </div>
    </form>
  );
}
