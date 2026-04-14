import { useState } from "react";
import { clsx } from "clsx";
import { useModeStore } from "@/lib/stores/mode-store";
import { useAuthStore } from "@/lib/stores/auth-store";
import { SimpleInvoiceForm } from "@/components/simple-mode/SimpleInvoiceForm";
import { useCreateInvoice, useInvoiceAction, useInvoiceAging, useInvoices } from "@/lib/hooks/useApi";
import type { InvoiceStatus } from "@/types";

const statusBadge: Record<InvoiceStatus, string> = {
  DRAFT: "bg-gray-100 text-gray-800",
  SENT: "bg-blue-100 text-blue-800",
  PARTIALLY_PAID: "bg-yellow-100 text-yellow-800",
  PAID: "bg-green-100 text-green-800",
  OVERDUE: "bg-red-100 text-red-800",
  WRITTEN_OFF: "bg-gray-200 text-gray-500",
};

export function InvoicesPage() {
  const { simpleMode } = useModeStore();
  const activeEntity = useAuthStore((state) => state.activeEntity);
  const { data: invoices = [], isLoading } = useInvoices(activeEntity?.id);
  const { data: aging } = useInvoiceAging(activeEntity?.id);
  const createInvoice = useCreateInvoice();
  const sendInvoice = useInvoiceAction("send");
  const payInvoice = useInvoiceAction("payments");
  const writeOffInvoice = useInvoiceAction("write-off");
  const [showForm, setShowForm] = useState(simpleMode);

  async function handleCreateInvoice(data: { counterparty: string; dueDate: string; lines: Array<{ description: string; quantity: string; unitPrice: string }> }) {
    if (!activeEntity) return;
    await createInvoice.mutateAsync({
      entity_id: activeEntity.id,
      counterparty: data.counterparty,
      issue_date: new Date().toISOString().split("T")[0],
      due_date: data.dueDate,
      currency: activeEntity.baseCurrency,
      line_items: data.lines.map((line) => ({
        description: line.description,
        quantity: Number(line.quantity),
        unit_price: line.unitPrice,
        tax_rate: "0.10",
      })),
    });
    setShowForm(false);
  }

  return (
    <div className="space-y-6">
      <div className="flex items-center justify-between gap-4">
        <h1 className="text-2xl font-bold text-gray-900">Invoices</h1>
        <button onClick={() => setShowForm((value) => !value)} className="rounded-lg bg-debit-blue px-4 py-2 text-sm font-medium text-white hover:bg-debit-blue/90">
          {showForm ? "Hide Form" : "New Invoice"}
        </button>
      </div>

      {aging && (
        <div className="grid grid-cols-2 gap-4 lg:grid-cols-4">
          {Object.entries(aging).map(([bucket, amount]) => (
            <div key={bucket} className="rounded-xl border border-gray-200 bg-white p-4 shadow-sm">
              <p className="text-sm text-gray-500">{bucket.replace("_", "-")}</p>
              <p className="text-xl font-semibold text-gray-900">{amount}</p>
            </div>
          ))}
        </div>
      )}

      {showForm && <SimpleInvoiceForm onSubmit={handleCreateInvoice} submitting={createInvoice.isPending} />}

      <div className="overflow-hidden rounded-xl border border-gray-200 bg-white shadow-sm">
        <table className="w-full text-sm">
          <thead>
            <tr className="border-b border-gray-200 bg-gray-50 text-left text-xs font-medium uppercase text-gray-500">
              <th className="px-4 py-3">Invoice #</th>
              <th className="px-4 py-3">Client</th>
              <th className="px-4 py-3">Due Date</th>
              <th className="px-4 py-3 text-right">Total</th>
              <th className="px-4 py-3">Status</th>
              <th className="px-4 py-3 text-right">Actions</th>
            </tr>
          </thead>
          <tbody className="divide-y divide-gray-100">
            {isLoading ? (
              <tr><td className="px-4 py-6 text-sm text-gray-500" colSpan={6}>Loading invoices...</td></tr>
            ) : invoices.length === 0 ? (
              <tr><td className="px-4 py-6 text-sm text-gray-500" colSpan={6}>No invoices created yet.</td></tr>
            ) : invoices.map((invoice) => (
              <tr key={invoice.id} className="hover:bg-gray-50 transition-colors">
                <td className="px-4 py-3 font-medium text-gray-900">{invoice.invoiceNumber}</td>
                <td className="px-4 py-3 text-gray-600">{invoice.counterparty}</td>
                <td className="px-4 py-3 text-gray-600">{invoice.dueDate}</td>
                <td className="px-4 py-3 text-right font-mono">{invoice.total.amount} {invoice.total.currency}</td>
                <td className="px-4 py-3"><span className={clsx("rounded-full px-2 py-0.5 text-xs font-medium", statusBadge[invoice.status])}>{invoice.status.replace(/_/g, " ")}</span></td>
                <td className="px-4 py-3 text-right">
                  <div className="flex justify-end gap-2 text-xs">
                    {invoice.status === "DRAFT" && <button onClick={() => sendInvoice.mutate({ invoiceId: invoice.id })} className="font-medium text-debit-blue hover:underline">Send</button>}
                    {(invoice.status === "SENT" || invoice.status === "PARTIALLY_PAID" || invoice.status === "OVERDUE") && <button onClick={() => payInvoice.mutate({ invoiceId: invoice.id, body: { amount: invoice.total.amount } })} className="font-medium text-ledger-green hover:underline">Record payment</button>}
                    {(invoice.status === "SENT" || invoice.status === "PARTIALLY_PAID" || invoice.status === "OVERDUE") && <button onClick={() => writeOffInvoice.mutate({ invoiceId: invoice.id })} className="font-medium text-ledger-red hover:underline">Write off</button>}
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
