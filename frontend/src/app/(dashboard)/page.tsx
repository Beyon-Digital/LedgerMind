"use client";

import { AIAssistant } from "../../components/simple-mode/AIAssistant";
import { GuidedOnboarding } from "../../components/simple-mode/GuidedOnboarding";
import { HealthDashboard } from "../../components/simple-mode/HealthDashboard";
import { FinancialChart } from "../../components/shared/FinancialChart";
import { useModeStore } from "../../lib/stores/mode-store";

export default function DashboardHome(): JSX.Element {
  const { simpleMode } = useModeStore();

  if (simpleMode) {
    return (
      <section>
        <GuidedOnboarding />
        <AIAssistant />
        <HealthDashboard />
      </section>
    );
  }

  return (
    <FinancialChart
      title="Revenue Trend"
      points={[
        { label: "Jan", value: 12000 },
        { label: "Feb", value: 13200 },
        { label: "Mar", value: 14550 },
      ]}
    />
  );
}
