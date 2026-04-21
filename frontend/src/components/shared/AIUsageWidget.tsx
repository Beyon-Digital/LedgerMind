import { Zap } from "lucide-react";
import { useAIUsage } from "@/lib/hooks/useApi";
import { useAuthStore } from "@/lib/stores/auth-store";

export function AIUsageWidget() {
  const hasFeature = useAuthStore((s) => s.hasFeature);
  const { data, isLoading } = useAIUsage();

  if (!hasFeature("copilot_chat")) return null;

  if (isLoading || !data) {
    return (
      <div className="rounded-xl border border-gray-200 bg-white p-4 shadow-sm animate-pulse">
        <div className="h-4 w-32 rounded bg-gray-200" />
      </div>
    );
  }

  const pct = data.unlimited
    ? 0
    : data.monthly_limit
    ? Math.min(100, Math.round((data.current_month_tokens / data.monthly_limit) * 100))
    : 0;

  const barColor = pct > 90 ? "bg-red-500" : pct > 70 ? "bg-amber-400" : "bg-credit-purple";

  return (
    <div className="rounded-xl border border-gray-200 bg-white p-4 shadow-sm">
      <div className="flex items-center gap-2 mb-3">
        <Zap className="h-4 w-4 text-credit-purple" />
        <span className="text-sm font-semibold text-gray-900">AI Usage</span>
        <span className="ml-auto rounded-full bg-gray-100 px-2 py-0.5 text-xs capitalize text-gray-600">
          {data.subscription_tier}
        </span>
      </div>
      <div className="space-y-2">
        <div className="flex justify-between text-xs text-gray-500">
          <span>{data.current_month_tokens.toLocaleString()} tokens used</span>
          <span>{data.unlimited ? "Unlimited" : `${data.monthly_limit?.toLocaleString()} limit`}</span>
        </div>
        {!data.unlimited && data.monthly_limit && (
          <div className="h-1.5 rounded-full bg-gray-100">
            <div className={`h-1.5 rounded-full transition-all ${barColor}`} style={{ width: `${pct}%` }} />
          </div>
        )}
      </div>
    </div>
  );
}
