import { useModeStore } from "@/lib/stores/mode-store";
import { SimpleInvoiceForm } from "@/components/simple-mode/SimpleInvoiceForm";
import { clsx } from "clsx";
import type { Invoice, InvoiceStatus } from "@/types";

const statusBadge: Record<InvoiceStatus, string> = {
  DRAFT: "bg-gray-100 text-gray-800",
  SENT: "bg-blue-100 text-blue-800",
  PARTIALLY_PAID: "bg-yellow-100 text-yellow-800",
  PAID: "bg-green-100 text-green-800",
  OVERDUE: "bg-red-100 text-red-800",
  WRITTEN_OFF: "bg-gray-200 text-gray-500",
};

const sampleInvoices: Invoice[] = [
  {
    id: "inv-1", invoiceNumber: "INV-001", counterparty: "Acme Corp", issueDate: "2026-03-01", dueDate: "2026-03-31",
    lineItems: [], subtotal: { amount: "10000.00", currency: "USD" }, taxAmount: { amount: "1000.00", currency: "USD" },
    total: { amount: "11000.00", currency: "USD" }, status: "SENT", entityId: "entity-1",
  },
  {
    id: "inv-2", invoiceNumber: "INV-002", counterparty: "Beta LLC", issueDate: "2026-02-15", dueDate: "2026-03-15",
    lineItems: [], subtotal: { amount: "5000.00", currency: "USD" }, taxAmount: { amount: "500.00", currency: "USD" },
    total: { amount: "5500.00", currency: "USD" }, status: "OVERDUE", entityId: "entity-1",
  },
  {
    id: "inv-3", invoiceNumber: "INV-003", counterparty: "Gamma Inc", issueDate: "2026-03-10", dueDate: "2026-04-10",
    lineItems: [], subtotal: { amount: "15000.00", currency: "USD" }, taxAmount: { amount: "1500.00", currency: "USD" },
    total: { amount: "16500.00", currency: "USD" }, status: "PAID", entityId: "entity-1",
  },
];

export function InvoicesPage() {
  const { simpleMode } = useModeStore();

  return (
    <div className="space-y-6">
      <h1 className="text-2xl font-bold text-gray-900">Invoices</h1>

      {simpleMode && <SimpleInvoiceForm />}

      <div className="rounded-xl border border-gray-200 bg-white shadow-sm overflow-hidden">
        <table className="w-full text-sm">
          <thead>
            <tr className="border-b border-gray-200 bg-gray-50 text-left text-xs font-medium uppercase text-gray-500">
              <th className="px-4 py-3">Invoice #</th>
              <th className="px-4 py-3">Client</th>
              <th className="px-4 py-3">Due Date</th>
              <th className="px-4 py-3 text-right">Total</th>
              <th className="px-4 py-3">Status</th>
            </tr>
          </thead>
          <tbody className="divide-y divide-gray-100">
            {sampleInvoices.map((inv) => (
              <tr key={inv.id} className="hover:bg-gray-50 transition-colors">
                <td className="px-4 py-3 font-medium text-gray-900">{inv.invoiceNumber}</td>
                <td className="px-4 py-3 text-gray-600">{inv.counterparty}</td>
                <td className="px-4 py-3 text-gray-600">{inv.dueDate}</td>
                <td className="px-4 py-3 text-right font-mono">{inv.total.amount} {inv.total.currency}</td>
                <td className="px-4 py-3">
                  <span className={clsx("rounded-full px-2 py-0.5 text-xs font-medium", statusBadge[inv.status])}>
                    {inv.status.replace("_", " ")}
                  </span>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </div>
  );
}
