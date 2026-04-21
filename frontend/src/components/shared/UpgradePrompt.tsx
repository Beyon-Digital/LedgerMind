import { Lock } from "lucide-react";
import { useNavigate } from "react-router-dom";
import { useTranslation } from "react-i18next";

interface UpgradePromptProps {
  feature: string;
  requiredTier?: string;
  compact?: boolean;
}

export function UpgradePrompt({ feature, requiredTier = "Pro", compact = false }: UpgradePromptProps) {
  const { t } = useTranslation();
  const navigate = useNavigate();

  if (compact) {
    return (
      <div className="flex items-center gap-1.5 rounded-md bg-amber-50 px-2 py-1 text-xs text-amber-700 border border-amber-200">
        <Lock className="h-3 w-3" />
        <span>{requiredTier}+ required</span>
      </div>
    );
  }
  return (
    <div className="flex flex-col items-center justify-center gap-3 rounded-xl border border-dashed border-amber-300 bg-amber-50 p-8 text-center">
      <div className="flex h-12 w-12 items-center justify-center rounded-full bg-amber-100">
        <Lock className="h-6 w-6 text-amber-600" />
      </div>
      <div>
        <p className="text-sm font-semibold text-amber-900">{t("upgrade_title")}</p>
        <p className="mt-1 text-xs text-amber-700">
          <span className="capitalize">{feature.replace(/_/g, " ")}</span>{" "}
          {t("upgrade_description")}
        </p>
      </div>
      <button
        onClick={() => navigate("/dashboard/billing")}
        className="rounded-lg bg-credit-purple px-4 py-2 text-xs font-medium text-white hover:bg-credit-purple/90"
      >
        {t("upgrade_cta")}
      </button>
    </div>
  );
}
