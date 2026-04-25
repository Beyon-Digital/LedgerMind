import { FileText, Plus, Trash2, Users } from "lucide-react";
import { useCollaborativeState } from "@/lib/collaboration/useCollaborativeState";

interface LineItem {
  description: string;
  quantity: string;
  unitPrice: string;
}

interface InvoiceDraftState {
  counterparty: string;
  dueDate: string;
  lines: LineItem[];
}

export function SimpleInvoiceForm({ onSubmit, submitting }: { onSubmit?: (data: { counterparty: string; dueDate: string; lines: LineItem[] }) => void | Promise<void>; submitting?: boolean }) {
  const { state, setState, connection } = useCollaborativeState<InvoiceDraftState>(
    "invoice-draft-room",
    {
      counterparty: "",
      dueDate: new Date().toISOString().split("T")[0],
      lines: [{ description: "", quantity: "1", unitPrice: "" }],
    },
  );

  function addLine() {
    setState((prev) => ({ ...prev, lines: [...prev.lines, { description: "", quantity: "1", unitPrice: "" }] }));
  }

  function removeLine(index: number) {
    setState((prev) => ({ ...prev, lines: prev.lines.filter((_, i) => i !== index) }));
  }

  function updateLine(index: number, field: keyof LineItem, value: string) {
    setState((prev) => ({
      ...prev,
      lines: prev.lines.map((line, lineIndex) => (lineIndex === index ? { ...line, [field]: value } : line)),
    }));
  }

  const total = state.lines.reduce((sum, line) => sum + Number(line.quantity || 0) * Number(line.unitPrice || 0), 0);

  return (
    <div className="rounded-xl border border-gray-200 bg-white p-6 shadow-sm">
      <div className="mb-6 flex items-center justify-between gap-4">
        <div className="flex items-center gap-2">
          <FileText className="h-5 w-5 text-debit-blue" />
          <h3 className="text-lg font-semibold text-gray-900">Create Invoice</h3>
        </div>
        <div className="flex items-center gap-2 rounded-full bg-gray-100 px-3 py-1 text-xs text-gray-600">
          <Users className="h-3.5 w-3.5" />
          {connection.status === "connected" ? `${connection.presence} collaborator${connection.presence === 1 ? "" : "s"}` : "Collaboration offline"}
        </div>
      </div>

      <div className="mb-6 grid grid-cols-1 gap-4 sm:grid-cols-2">
        <div>
          <label className="mb-1 block text-sm font-medium text-gray-700">Client / Supplier</label>
          <input
            value={state.counterparty}
            onChange={(e) => setState((prev) => ({ ...prev, counterparty: e.target.value }))}
            placeholder="Company name"
            className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm focus:border-debit-blue focus:outline-none focus:ring-1 focus:ring-debit-blue"
          />
        </div>
        <div>
          <label className="mb-1 block text-sm font-medium text-gray-700">Due Date</label>
          <input
            type="date"
            value={state.dueDate}
            onChange={(e) => setState((prev) => ({ ...prev, dueDate: e.target.value }))}
            className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm focus:border-debit-blue focus:outline-none focus:ring-1 focus:ring-debit-blue"
          />
        </div>
      </div>

      <div className="mb-4 space-y-3">
        {state.lines.map((line, index) => (
          <div key={index} className="flex items-end gap-2">
            <div className="flex-1">
              {index === 0 && <label className="mb-1 block text-xs font-medium text-gray-500">Description</label>}
              <input value={line.description} onChange={(e) => updateLine(index, "description", e.target.value)} placeholder="Item description" className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm focus:border-debit-blue focus:outline-none" />
            </div>
            <div className="w-20">
              {index === 0 && <label className="mb-1 block text-xs font-medium text-gray-500">Qty</label>}
              <input value={line.quantity} onChange={(e) => updateLine(index, "quantity", e.target.value)} type="number" min="1" className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm focus:border-debit-blue focus:outline-none" />
            </div>
            <div className="w-28">
              {index === 0 && <label className="mb-1 block text-xs font-medium text-gray-500">Unit Price</label>}
              <input value={line.unitPrice} onChange={(e) => updateLine(index, "unitPrice", e.target.value)} type="number" step="0.01" placeholder="0.00" className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm focus:border-debit-blue focus:outline-none" />
            </div>
            <button
              type="button"
              onClick={() => removeLine(index)}
              disabled={state.lines.length === 1}
              aria-label="Remove line item"
              title={state.lines.length === 1 ? "At least one line item is required" : "Remove line item"}
              className="rounded-lg p-2 text-gray-400 transition-colors hover:bg-red-50 hover:text-ledger-red focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ledger-red disabled:opacity-30"
            >
              <Trash2 className="h-4 w-4" />
            </button>
          </div>
        ))}
      </div>

      <button type="button" onClick={addLine} className="mb-6 flex items-center gap-1 text-sm font-medium text-debit-blue hover:underline">
        <Plus className="h-4 w-4" /> Add line item
      </button>

      <div className="flex items-center justify-between border-t border-gray-200 pt-4">
        <p className="text-lg font-bold text-gray-900">Total: ${total.toFixed(2)}</p>
        <button type="button" disabled={submitting || !state.counterparty || state.lines.some((line) => !line.description || !line.unitPrice)} onClick={() => onSubmit?.({ counterparty: state.counterparty, dueDate: state.dueDate, lines: state.lines })} className="rounded-lg bg-debit-blue px-6 py-2 text-sm font-medium text-white hover:bg-debit-blue/90 disabled:opacity-50">
          {submitting ? "Creating..." : "Create Invoice"}
        </button>
      </div>
    </div>
  );
}
