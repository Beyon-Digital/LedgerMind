import { useState } from "react";
import { FileText, Plus, Trash2 } from "lucide-react";

interface LineItem {
  description: string;
  quantity: string;
  unitPrice: string;
}

export function SimpleInvoiceForm() {
  const [counterparty, setCounterparty] = useState("");
  const [dueDate, setDueDate] = useState("");
  const [lines, setLines] = useState<LineItem[]>([{ description: "", quantity: "1", unitPrice: "" }]);

  function addLine() {
    setLines((prev) => [...prev, { description: "", quantity: "1", unitPrice: "" }]);
  }

  function removeLine(index: number) {
    setLines((prev) => prev.filter((_, i) => i !== index));
  }

  function updateLine(index: number, field: keyof LineItem, value: string) {
    setLines((prev) => prev.map((l, i) => (i === index ? { ...l, [field]: value } : l)));
  }

  const total = lines.reduce((sum, l) => sum + parseFloat(l.quantity || "0") * parseFloat(l.unitPrice || "0"), 0);

  return (
    <div className="rounded-xl border border-gray-200 bg-white p-6 shadow-sm">
      <div className="flex items-center gap-2 mb-6">
        <FileText className="h-5 w-5 text-debit-blue" />
        <h3 className="text-lg font-semibold text-gray-900">Create Invoice</h3>
      </div>

      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 mb-6">
        <div>
          <label className="block text-sm font-medium text-gray-700 mb-1">Client / Supplier</label>
          <input
            value={counterparty}
            onChange={(e) => setCounterparty(e.target.value)}
            placeholder="Company name"
            className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm focus:border-debit-blue focus:outline-none focus:ring-1 focus:ring-debit-blue"
          />
        </div>
        <div>
          <label className="block text-sm font-medium text-gray-700 mb-1">Due Date</label>
          <input
            type="date"
            value={dueDate}
            onChange={(e) => setDueDate(e.target.value)}
            className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm focus:border-debit-blue focus:outline-none focus:ring-1 focus:ring-debit-blue"
          />
        </div>
      </div>

      <div className="space-y-3 mb-4">
        {lines.map((line, i) => (
          <div key={i} className="flex gap-2 items-end">
            <div className="flex-1">
              {i === 0 && <label className="block text-xs font-medium text-gray-500 mb-1">Description</label>}
              <input
                value={line.description}
                onChange={(e) => updateLine(i, "description", e.target.value)}
                placeholder="Item description"
                className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm focus:border-debit-blue focus:outline-none"
              />
            </div>
            <div className="w-20">
              {i === 0 && <label className="block text-xs font-medium text-gray-500 mb-1">Qty</label>}
              <input
                value={line.quantity}
                onChange={(e) => updateLine(i, "quantity", e.target.value)}
                type="number"
                min="1"
                className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm focus:border-debit-blue focus:outline-none"
              />
            </div>
            <div className="w-28">
              {i === 0 && <label className="block text-xs font-medium text-gray-500 mb-1">Unit Price</label>}
              <input
                value={line.unitPrice}
                onChange={(e) => updateLine(i, "unitPrice", e.target.value)}
                type="number"
                step="0.01"
                placeholder="0.00"
                className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm focus:border-debit-blue focus:outline-none"
              />
            </div>
            <button
              onClick={() => removeLine(i)}
              disabled={lines.length === 1}
              className="p-2 text-gray-400 hover:text-ledger-red disabled:opacity-30"
            >
              <Trash2 className="h-4 w-4" />
            </button>
          </div>
        ))}
      </div>

      <button onClick={addLine} className="flex items-center gap-1 text-sm font-medium text-debit-blue hover:underline mb-6">
        <Plus className="h-4 w-4" /> Add line item
      </button>

      <div className="flex items-center justify-between border-t border-gray-200 pt-4">
        <p className="text-lg font-bold text-gray-900">Total: ${total.toFixed(2)}</p>
        <button className="rounded-lg bg-debit-blue px-6 py-2 text-sm font-medium text-white hover:bg-debit-blue/90">
          Create Invoice
        </button>
      </div>
    </div>
  );
}
