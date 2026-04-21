import { useState } from "react";
import { CheckCircle, Clock, FileText, Loader2, XCircle } from "lucide-react";
import { useTranslation } from "react-i18next";
import { useAuthStore } from "@/lib/stores/auth-store";
import {
  useApproveFiling,
  useCatalogJurisdictions,
  usePrepareFiling,
  useSubmitFiling,
  useTaxFilings,
} from "@/lib/hooks/useApi";
import { UpgradePrompt } from "@/components/shared/UpgradePrompt";
import type { TaxFiling } from "@/types";

const statusIcon: Record<TaxFiling["status"], React.ReactElement> = {
  draft: <Clock className="h-4 w-4 text-gray-400" />,
  pending_approval: <Clock className="h-4 w-4 text-amber-500" />,
  submitted: <CheckCircle className="h-4 w-4 text-blue-500" />,
  accepted: <CheckCircle className="h-4 w-4 text-ledger-green" />,
  rejected: <XCircle className="h-4 w-4 text-ledger-red" />,
};

export function TaxFilingPage() {
  const { t } = useTranslation();
  const activeEntity = useAuthStore((s) => s.activeEntity);
  const hasFeature = useAuthStore((s) => s.hasFeature);
  const { data: filings = [], isLoading } = useTaxFilings(activeEntity?.id);
  const { data: jurisdictions = [] } = useCatalogJurisdictions();
  const prepare = usePrepareFiling();
  const approveFiling = useApproveFiling();
  const submitFiling = useSubmitFiling();
  const [form, setForm] = useState({ period_start: "", period_end: "", jurisdiction: "AU" });

  if (!hasFeature("tax_filing")) {
    return (
      <div className="space-y-6">
        <h1 className="text-2xl font-bold text-gray-900">{t("tax_title")}</h1>
        <UpgradePrompt feature="tax_filing" requiredTier="Pro" />
      </div>
    );
  }

  async function handlePrepare() {
    if (!activeEntity || !form.period_start || !form.period_end) return;
    await prepare.mutateAsync({
      entity_id: activeEntity.id,
      period_start: form.period_start,
      period_end: form.period_end,
      jurisdiction: form.jurisdiction,
    });
  }

  return (
    <div className="space-y-6">
      <h1 className="text-2xl font-bold text-gray-900">{t("tax_title")}</h1>

      {/* Prepare form */}
      <div className="rounded-xl border border-gray-200 bg-white p-6 shadow-sm">
        <h2 className="mb-4 text-sm font-semibold text-gray-900">{t("tax_new_filing")}</h2>
        <div className="grid grid-cols-1 gap-4 sm:grid-cols-4">
          <div>
            <label className="block text-xs font-medium text-gray-700 mb-1">{t("common_period_start")}</label>
            <input
              type="date"
              value={form.period_start}
              onChange={(e) => setForm((f) => ({ ...f, period_start: e.target.value }))}
              className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm focus:border-credit-purple focus:outline-none"
            />
          </div>
          <div>
            <label className="block text-xs font-medium text-gray-700 mb-1">{t("common_period_end")}</label>
            <input
              type="date"
              value={form.period_end}
              onChange={(e) => setForm((f) => ({ ...f, period_end: e.target.value }))}
              className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm focus:border-credit-purple focus:outline-none"
            />
          </div>
          <div>
            <label className="block text-xs font-medium text-gray-700 mb-1">{t("tax_jurisdiction")}</label>
            <select
              value={form.jurisdiction}
              onChange={(e) => setForm((f) => ({ ...f, jurisdiction: e.target.value }))}
              className="w-full rounded-lg border border-gray-300 px-3 py-2 text-sm focus:border-credit-purple focus:outline-none"
            >
              {jurisdictions.length === 0 && (
                <>
                  <option value="AU">AU</option>
                  <option value="US">US</option>
                  <option value="UK">UK</option>
                  <option value="EU">EU</option>
                  <option value="IN">IN</option>
                </>
              )}
              {jurisdictions.map((j) => (
                <option key={j.code} value={j.code}>
                  {j.name}
                </option>
              ))}
            </select>
          </div>
          <div className="flex items-end">
            <button
              onClick={handlePrepare}
              disabled={prepare.isPending}
              className="flex w-full items-center justify-center gap-2 rounded-lg bg-credit-purple px-4 py-2 text-sm font-medium text-white hover:bg-credit-purple/90 disabled:opacity-60"
            >
              {prepare.isPending && <Loader2 className="h-4 w-4 animate-spin" />}
              {t("tax_prepare")}
            </button>
          </div>
        </div>
      </div>

      {/* Filing history */}
      <div className="rounded-xl border border-gray-200 bg-white shadow-sm">
        <div className="border-b border-gray-200 px-6 py-4">
          <h2 className="text-sm font-semibold text-gray-900">Filing History</h2>
        </div>
        {isLoading ? (
          <div className="flex items-center justify-center py-12">
            <Loader2 className="h-6 w-6 animate-spin text-gray-400" />
          </div>
        ) : filings.length === 0 ? (
          <p className="px-6 py-8 text-sm text-gray-500">No filings yet.</p>
        ) : (
          <div className="divide-y divide-gray-100">
            {filings.map((filing: TaxFiling) => (
              <div key={filing.id} className="flex items-center gap-4 px-6 py-4">
                <FileText className="h-5 w-5 flex-shrink-0 text-gray-400" />
                <div className="flex-1 min-w-0">
                  <div className="flex items-center gap-2">
                    <span className="text-sm font-medium text-gray-900">
                      {filing.filing_type} — {filing.jurisdiction}
                    </span>
                    {statusIcon[filing.status] ?? null}
                    <span className="text-xs capitalize text-gray-500">{filing.status.replace(/_/g, " ")}</span>
                  </div>
                  <p className="text-xs text-gray-400">
                    {filing.period_start} → {filing.period_end}
                    {filing.filing_reference && ` · Ref: ${filing.filing_reference}`}
                  </p>
                </div>
                <div className="flex gap-2">
                  {filing.status === "draft" && (
                    <button
                      onClick={() => approveFiling.mutate(filing.id)}
                      disabled={approveFiling.isPending}
                      className="rounded bg-amber-50 px-3 py-1 text-xs font-medium text-amber-700 hover:bg-amber-100 disabled:opacity-50"
                    >
                      {t("tax_approve")}
                    </button>
                  )}
                  {filing.status === "pending_approval" && (
                    <button
                      onClick={() => submitFiling.mutate(filing.id)}
                      disabled={submitFiling.isPending}
                      className="rounded bg-blue-50 px-3 py-1 text-xs font-medium text-blue-700 hover:bg-blue-100 disabled:opacity-50"
                    >
                      {t("tax_submit")}
                    </button>
                  )}
                </div>
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
