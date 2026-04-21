import { useState } from "react";
import { useTranslation } from "react-i18next";
import { CreditCard, CheckCircle, Zap } from "lucide-react";
import {
  useBillingPlans,
  useOrgSubscription,
  useBillingInvoices,
  useCheckoutSubscription,
  useCancelSubscription,
  useAIUsage,
} from "@/lib/hooks/useApi";

export function BillingPage() {
  const { t } = useTranslation();
  const { data: plans = [] } = useBillingPlans();
  const { data: subscription } = useOrgSubscription();
  const { data: invoices = [] } = useBillingInvoices();
  const { data: usage } = useAIUsage();
  const checkout = useCheckoutSubscription();
  const cancelSub = useCancelSubscription();
  const [selectedInterval, setSelectedInterval] = useState<"monthly" | "annual">("monthly");

  async function handleCheckout(planId: string) {
    const result = await checkout.mutateAsync({ plan_id: planId, billing_interval: selectedInterval });
    if (result.checkout_url) {
      window.location.href = result.checkout_url;
    }
  }

  const currentPlan = subscription && "plan" in subscription ? subscription : null;

  return (
    <div className="space-y-8">
      <div className="flex items-center gap-3">
        <CreditCard className="h-7 w-7 text-ledger-green" />
        <h1 className="text-2xl font-bold text-gray-900">{t("billing_title")}</h1>
      </div>

      {/* Current Subscription */}
      {currentPlan?.plan && (
        <div className="rounded-xl border border-ledger-green/30 bg-ledger-green/5 p-6">
          <div className="flex items-center justify-between">
            <div>
              <p className="text-sm text-gray-500">{t("billing_current_plan")}</p>
              <p className="text-xl font-bold text-gray-900">{currentPlan.plan.name}</p>
              <p className="text-sm text-gray-600 capitalize">{currentPlan.status}</p>
            </div>
            <CheckCircle className="h-8 w-8 text-ledger-green" />
          </div>
          {currentPlan.current_period_end && (
            <p className="mt-2 text-xs text-gray-500">
              Renews on {new Date(currentPlan.current_period_end).toLocaleDateString()}
              {currentPlan.cancel_at_period_end && " (cancels at end of period)"}
            </p>
          )}
          {!currentPlan.cancel_at_period_end && (
            <button
              onClick={() => cancelSub.mutate()}
              disabled={cancelSub.isPending}
              className="mt-4 text-sm text-red-600 hover:underline disabled:opacity-50"
            >
              {t("billing_cancel")}
            </button>
          )}
        </div>
      )}

      {/* Plans */}
      <div>
        <div className="mb-4 flex items-center gap-4">
          <h2 className="text-lg font-semibold text-gray-900">Plans</h2>
          <div className="flex rounded-lg border border-gray-200 bg-gray-50 p-0.5">
            {(["monthly", "annual"] as const).map((interval) => (
              <button
                key={interval}
                onClick={() => setSelectedInterval(interval)}
                className={`rounded-md px-4 py-1.5 text-sm font-medium transition-colors ${
                  selectedInterval === interval ? "bg-white text-gray-900 shadow-sm" : "text-gray-500 hover:text-gray-700"
                }`}
              >
                {t(`billing_${interval}`)}
              </button>
            ))}
          </div>
        </div>
        <div className="grid gap-4 md:grid-cols-3 lg:grid-cols-4">
          {plans.map((plan) => (
            <div key={plan.id} className="rounded-xl border border-gray-200 bg-white p-6 shadow-sm">
              <div className="mb-4 flex items-center gap-2">
                <Zap className="h-5 w-5 text-ledger-green" />
                <h3 className="font-semibold text-gray-900">{plan.name}</h3>
              </div>
              <div className="mb-4">
                <span className="text-3xl font-bold text-gray-900">
                  {plan.currency} {(plan.amount / 100).toFixed(0)}
                </span>
                <span className="text-sm text-gray-500">
                  {plan.billing_interval === "monthly"
                    ? t("billing_per_month")
                    : plan.billing_interval === "annual"
                    ? t("billing_per_year")
                    : ""}
                </span>
              </div>
              <p className="mb-4 text-xs capitalize text-gray-500">{plan.feature_tier} tier</p>
              <button
                onClick={() => handleCheckout(plan.id)}
                disabled={checkout.isPending}
                className="w-full rounded-lg bg-ledger-green px-4 py-2 text-sm font-medium text-white hover:bg-ledger-green/90 disabled:opacity-50"
              >
                {t("billing_checkout")}
              </button>
            </div>
          ))}
        </div>
      </div>

      {/* AI Usage */}
      {usage && (
        <div className="rounded-xl border border-gray-200 bg-white p-6 shadow-sm">
          <h2 className="mb-4 text-lg font-semibold text-gray-900">{t("billing_usage")}</h2>
          <div className="flex items-center gap-4">
            <div className="flex-1">
              <div className="flex justify-between text-sm text-gray-600">
                <span>{usage.current_month_tokens.toLocaleString()} tokens used</span>
                {usage.monthly_limit && <span>{usage.monthly_limit.toLocaleString()} limit</span>}
              </div>
              {usage.monthly_limit && (
                <div className="mt-1 h-2 rounded-full bg-gray-100">
                  <div
                    className="h-2 rounded-full bg-ledger-green"
                    style={{ width: `${Math.min(100, (usage.current_month_tokens / usage.monthly_limit) * 100)}%` }}
                  />
                </div>
              )}
              {usage.unlimited && <p className="text-sm text-ledger-green">Unlimited</p>}
            </div>
          </div>
        </div>
      )}

      {/* Billing History */}
      {invoices.length > 0 && (
        <div className="rounded-xl border border-gray-200 bg-white shadow-sm">
          <div className="border-b border-gray-200 px-6 py-4">
            <h2 className="text-lg font-semibold text-gray-900">{t("billing_history")}</h2>
          </div>
          <table className="w-full">
            <thead>
              <tr className="border-b border-gray-100">
                <th className="px-6 py-3 text-left text-xs font-medium text-gray-500">{t("billing_invoice_date")}</th>
                <th className="px-6 py-3 text-left text-xs font-medium text-gray-500">{t("billing_invoice_amount")}</th>
                <th className="px-6 py-3 text-left text-xs font-medium text-gray-500">{t("billing_invoice_status")}</th>
              </tr>
            </thead>
            <tbody>
              {invoices.map((inv) => (
                <tr key={inv.id} className="border-b border-gray-50">
                  <td className="px-6 py-3 text-sm text-gray-600">{new Date(inv.created_at).toLocaleDateString()}</td>
                  <td className="px-6 py-3 text-sm text-gray-900">
                    {inv.currency} {(inv.amount / 100).toFixed(2)}
                  </td>
                  <td className="px-6 py-3 text-sm capitalize text-gray-600">{inv.status}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}
