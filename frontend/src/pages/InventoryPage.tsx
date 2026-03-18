import type { InventoryItem } from "@/types";

const sampleItems: InventoryItem[] = [
  { id: "item-1", sku: "WDG-001", name: "Widget A", quantity: 150, unitCost: { amount: "12.50", currency: "USD" }, totalValue: { amount: "1875.00", currency: "USD" }, entityId: "entity-1" },
  { id: "item-2", sku: "WDG-002", name: "Widget B", quantity: 75, unitCost: { amount: "24.00", currency: "USD" }, totalValue: { amount: "1800.00", currency: "USD" }, entityId: "entity-1" },
  { id: "item-3", sku: "GDG-001", name: "Gadget Pro", quantity: 30, unitCost: { amount: "89.99", currency: "USD" }, totalValue: { amount: "2699.70", currency: "USD" }, entityId: "entity-1" },
];

export function InventoryPage() {
  return (
    <div className="space-y-6">
      <div className="flex items-center justify-between">
        <h1 className="text-2xl font-bold text-gray-900">Inventory & Assets</h1>
        <button className="rounded-lg bg-debit-blue px-4 py-2 text-sm font-medium text-white hover:bg-debit-blue/90">
          Add Item
        </button>
      </div>

      <div className="rounded-xl border border-gray-200 bg-white shadow-sm overflow-hidden">
        <table className="w-full text-sm">
          <thead>
            <tr className="border-b border-gray-200 bg-gray-50 text-left text-xs font-medium uppercase text-gray-500">
              <th className="px-4 py-3">SKU</th>
              <th className="px-4 py-3">Name</th>
              <th className="px-4 py-3 text-right">Qty</th>
              <th className="px-4 py-3 text-right">Unit Cost</th>
              <th className="px-4 py-3 text-right">Total Value</th>
            </tr>
          </thead>
          <tbody className="divide-y divide-gray-100">
            {sampleItems.map((item) => (
              <tr key={item.id} className="hover:bg-gray-50">
                <td className="px-4 py-3 font-mono text-xs text-gray-500">{item.sku}</td>
                <td className="px-4 py-3 font-medium text-gray-900">{item.name}</td>
                <td className="px-4 py-3 text-right text-gray-600">{item.quantity}</td>
                <td className="px-4 py-3 text-right font-mono">{item.unitCost.amount} {item.unitCost.currency}</td>
                <td className="px-4 py-3 text-right font-mono font-medium">{item.totalValue.amount} {item.totalValue.currency}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </div>
  );
}
