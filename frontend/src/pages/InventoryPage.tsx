import { useState } from "react";
import { useAuthStore } from "@/lib/stores/auth-store";
import { useInventoryItems, useIssueInventoryItem, useReceiveInventoryItem } from "@/lib/hooks/useApi";

export function InventoryPage() {
  const activeEntity = useAuthStore((state) => state.activeEntity);
  const { data: items = [], isLoading } = useInventoryItems(activeEntity?.id);
  const receiveItem = useReceiveInventoryItem();
  const issueItem = useIssueInventoryItem();
  const [form, setForm] = useState({ sku: "", name: "", quantity: "1", unitCost: "0.00" });
  const [issueQty, setIssueQty] = useState<Record<string, string>>({});

  async function submitItem() {
    if (!activeEntity) return;
    await receiveItem.mutateAsync({
      entity_id: activeEntity.id,
      sku: form.sku,
      name: form.name,
      quantity: Number(form.quantity),
      unit_cost: form.unitCost,
      currency: activeEntity.baseCurrency,
    });
    setForm({ sku: "", name: "", quantity: "1", unitCost: "0.00" });
  }

  return (
    <div className="space-y-6">
      <div className="flex items-center justify-between">
        <h1 className="text-2xl font-bold text-gray-900">Inventory & Assets</h1>
      </div>

      <div className="grid grid-cols-1 gap-4 lg:grid-cols-5">
        <input value={form.sku} onChange={(e) => setForm((prev) => ({ ...prev, sku: e.target.value }))} className="rounded-lg border border-gray-300 px-3 py-2 text-sm" placeholder="SKU" />
        <input value={form.name} onChange={(e) => setForm((prev) => ({ ...prev, name: e.target.value }))} className="rounded-lg border border-gray-300 px-3 py-2 text-sm" placeholder="Item name" />
        <input value={form.quantity} onChange={(e) => setForm((prev) => ({ ...prev, quantity: e.target.value }))} className="rounded-lg border border-gray-300 px-3 py-2 text-sm" placeholder="Quantity" />
        <input value={form.unitCost} onChange={(e) => setForm((prev) => ({ ...prev, unitCost: e.target.value }))} className="rounded-lg border border-gray-300 px-3 py-2 text-sm" placeholder="Unit cost" />
        <button onClick={submitItem} className="rounded-lg bg-debit-blue px-4 py-2 text-sm font-medium text-white hover:bg-debit-blue/90">Receive</button>
      </div>

      <div className="overflow-hidden rounded-xl border border-gray-200 bg-white shadow-sm">
        <table className="w-full text-sm">
          <thead>
            <tr className="border-b border-gray-200 bg-gray-50 text-left text-xs font-medium uppercase text-gray-500">
              <th className="px-4 py-3">SKU</th>
              <th className="px-4 py-3">Name</th>
              <th className="px-4 py-3 text-right">Qty</th>
              <th className="px-4 py-3 text-right">Unit Cost</th>
              <th className="px-4 py-3 text-right">Total Value</th>
              <th className="px-4 py-3 text-right">Issue</th>
            </tr>
          </thead>
          <tbody className="divide-y divide-gray-100">
            {isLoading ? (
              <tr><td className="px-4 py-6 text-sm text-gray-500" colSpan={6}>Loading inventory...</td></tr>
            ) : items.length === 0 ? (
              <tr><td className="px-4 py-6 text-sm text-gray-500" colSpan={6}>No inventory items yet.</td></tr>
            ) : items.map((item) => (
              <tr key={item.id} className="hover:bg-gray-50">
                <td className="px-4 py-3 font-mono text-xs text-gray-500">{item.sku}</td>
                <td className="px-4 py-3 font-medium text-gray-900">{item.name}</td>
                <td className="px-4 py-3 text-right text-gray-600">{item.quantity}</td>
                <td className="px-4 py-3 text-right font-mono">{item.unitCost.amount} {item.unitCost.currency}</td>
                <td className="px-4 py-3 text-right font-mono font-medium">{item.totalValue.amount} {item.totalValue.currency}</td>
                <td className="px-4 py-3 text-right">
                  <div className="flex justify-end gap-2">
                    <input value={issueQty[item.id] ?? "1"} onChange={(e) => setIssueQty((prev) => ({ ...prev, [item.id]: e.target.value }))} className="w-16 rounded border border-gray-300 px-2 py-1 text-right text-sm" />
                    <button onClick={() => issueItem.mutate({ itemId: item.id, quantity: Number(issueQty[item.id] ?? 1) })} className="text-xs font-medium text-ledger-red hover:underline">Issue</button>
                  </div>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </div>
  );
}
