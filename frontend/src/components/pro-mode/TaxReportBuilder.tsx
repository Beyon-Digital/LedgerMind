import { useState } from "react";
import { FileCheck, AlertTriangle } from "lucide-react";
import { clsx } from "clsx";

const jurisdictions = [
  { code: "US", name: "United States (IRS)", reports: ["1040", "1120", "941"] },
  { code: "UK", name: "United Kingdom (HMRC)", reports: ["VAT Return", "Corporation Tax", "PAYE RTI"] },
  { code: "EU", name: "European Union", reports: ["OSS Return", "Domestic VAT"] },
  { code: "IN", name: "India (GST)", reports: ["GSTR-1", "GSTR-3B", "TDS Return"] },
  { code: "AU", name: "Australia (ATO)", reports: ["BAS", "STP", "Income Tax Return"] },
];

export function TaxReportBuilder() {
  const [selectedJurisdiction, setSelectedJurisdiction] = useState("");
  const [selectedReport, setSelectedReport] = useState("");
  const [periodStart, setPeriodStart] = useState("");
  const [periodEnd, setPeriodEnd] = useState("");

  const jurisdiction = jurisdictions.find((j) => j.code === selectedJurisdiction);

  return (
    <div className="rounded-xl border border-gray-200 bg-white p-6 shadow-sm">
      <div className="flex items-center gap-2 mb-6">
        <FileCheck className="h-5 w-5 text-ledger-green" />
        <h3 className="text-lg font-semibold text-gray-900">Tax Report Builder</h3>
      </div>

      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 mb-6">
        <div>
          <label className="block text-sm font-medium text-gray-700 mb-1">Jurisdiction</label>
          <select
            value={selectedJurisdiction}
            onChange={(e) => { setSelectedJurisdiction(e.target.value); setSelectedReport(""); }}
            className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm focus:border-ledger-green focus:outline-none focus:ring-1 focus:ring-ledger-green"
          >
            <option value="">Select jurisdiction</option>
            {jurisdictions.map((j) => (
              <option key={j.code} value={j.code}>{j.name}</option>
            ))}
          </select>
        </div>
        <div>
          <label className="block text-sm font-medium text-gray-700 mb-1">Report Type</label>
          <select
            value={selectedReport}
            onChange={(e) => setSelectedReport(e.target.value)}
            disabled={!selectedJurisdiction}
            className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm focus:border-ledger-green focus:outline-none focus:ring-1 focus:ring-ledger-green disabled:opacity-50"
          >
            <option value="">Select report</option>
            {jurisdiction?.reports.map((r) => (
              <option key={r} value={r}>{r}</option>
            ))}
          </select>
        </div>
        <div>
          <label className="block text-sm font-medium text-gray-700 mb-1">Period Start</label>
          <input type="date" value={periodStart} onChange={(e) => setPeriodStart(e.target.value)}
            className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm focus:border-ledger-green focus:outline-none focus:ring-1 focus:ring-ledger-green" />
        </div>
        <div>
          <label className="block text-sm font-medium text-gray-700 mb-1">Period End</label>
          <input type="date" value={periodEnd} onChange={(e) => setPeriodEnd(e.target.value)}
            className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm focus:border-ledger-green focus:outline-none focus:ring-1 focus:ring-ledger-green" />
        </div>
      </div>

      {selectedReport && (
        <div className="rounded-lg bg-yellow-50 border border-yellow-200 p-4 mb-6">
          <div className="flex items-center gap-2">
            <AlertTriangle className="h-5 w-5 text-yellow-600" />
            <p className="text-sm font-medium text-yellow-800">Human Approval Required</p>
          </div>
          <p className="mt-1 text-xs text-yellow-700">
            Tax reports require manual review before filing. The AI Copilot will prepare the data, but a qualified human must approve the submission.
          </p>
        </div>
      )}

      <div className="flex justify-end gap-2">
        <button
          disabled={!selectedReport || !periodStart || !periodEnd}
          className="rounded-lg border border-gray-300 px-4 py-2 text-sm font-medium text-gray-700 hover:bg-gray-50 disabled:opacity-50"
        >
          Preview Report
        </button>
        <button
          disabled={!selectedReport || !periodStart || !periodEnd}
          className="rounded-lg bg-ledger-green px-4 py-2 text-sm font-medium text-white hover:bg-ledger-green/90 disabled:opacity-50"
        >
          Generate & Submit for Approval
        </button>
      </div>
    </div>
  );
}
