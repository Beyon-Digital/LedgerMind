import { useQuery } from "@tanstack/react-query";

import {
  Button,
  DataCard,
  PageHeader,
  RecordRow,
} from "@finops/ui";
import { accountingApi } from "../../lib/accounting-api";
import { stale, workspaceKeys } from "../../lib/query";
import { navigate } from "../../lib/router";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";

/** AutomationsPage — live automation rules the Copilot has staged. */
export function AutomationsPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const automations = useQuery({
    queryKey: workspaceKeys.automations(tenant),
    staleTime: stale.feed,
    queryFn: ({ signal }) => accountingApi.automations({ signal }),
  });
  return (
    <div className="lm-page">
      <PageHeader
        title="Automations"
        subtitle="Safe, reviewable rules for reminders, categorization, and matching."
        actions={<Button icon="sparkles" onClick={() => navigate("/app/copilot")}>Ask Copilot</Button>}
      />
      <DataCard
        title="Rules"
        loading={automations.isLoading}
        error={automations.error ? { message: queryError(automations.error) } : null}
        onRetry={() => void automations.refetch()}
        empty={{
          title: "No automations yet",
          body: "Ask Copilot to draft a rule — every automation it proposes lands here.",
          action: (
            <Button variant="secondary" onClick={() => navigate("/app/copilot")}>
              Ask Copilot
            </Button>
          ),
        }}
      >
        {(automations.data ?? []).map((automation, index) => (
          <RecordRow
            key={automation.id ?? index}
            icon="automation"
            title={automation.name}
            subtitle={`${automation.required_scope ? `Scope · ${automation.required_scope}` : "Read-only automation"}${automation.created_at ? ` · Created ${shortDate(automation.created_at)}` : ""}`}
            status={{ label: "Configured", tone: "success" }}
          />
        ))}
      </DataCard>
    </div>
  );
}
