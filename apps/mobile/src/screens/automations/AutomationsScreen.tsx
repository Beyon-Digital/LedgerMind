import React from "react";
import { useRouter } from "expo-router";
import { useQuery } from "@tanstack/react-query";
import { Button, DataCard, ListRow } from "@finops/ui-native";

import { accountingApi } from "../../lib/api";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { ScreenShell } from "../../components/shell";

export function AutomationsScreen(): React.JSX.Element {
  const router = useRouter();
  const tenant = useActiveTenant();
  const automations = useQuery({
    queryKey: workspaceKeys.automations(tenant),
    staleTime: stale.feed,
    queryFn: ({ signal }) => accountingApi.automations({ signal }),
  });

  return (
    <ScreenShell title="Automations">
      <DataCard
        title="Rules"
        subtitle="Safe, reviewable rules for reminders, categorization, and matching"
        loading={automations.isLoading}
        error={automations.error ? { message: queryError(automations.error) } : null}
        onRetry={() => void automations.refetch()}
        aside={
          <Button size="sm" variant="secondary" icon="sparkles" onPress={() => router.push("/copilot" as never)}>
            Ask Copilot
          </Button>
        }
        empty={{
          title: "No automations yet",
          body: "Ask Copilot to draft a rule — every automation it proposes lands here.",
        }}
      >
        {(automations.data ?? []).map((automation, index) => (
          <ListRow
            key={automation.id ?? index}
            icon="automation"
            title={automation.name}
            subtitle={`${
              automation.required_scope
                ? `Scope · ${automation.required_scope}`
                : "Read-only automation"
            }${automation.created_at ? ` · Created ${shortDate(automation.created_at)}` : ""}`}
            status={{ label: "Configured", tone: "success" }}
          />
        ))}
      </DataCard>
    </ScreenShell>
  );
}
