import { useQuery } from "@tanstack/react-query";

import { Button, DataCard, PageHeader, RecordRow } from "@finops/ui";
import { listAutomations } from "../../lib/finance";
import { stale, workspaceKeys } from "../../lib/query";
import { navigate } from "../../lib/router";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";

/** AutomationsPage — live automation rules the Copilot has staged.
 * v2: `copilot/list_automations` (audit:read) — rows carry the registered
 * automation's schedule/approval mode/state/next due instead of the v1
 * engine-delegate shape. */
export function AutomationsPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const automations = useQuery({
    queryKey: workspaceKeys.automations(tenant),
    staleTime: stale.feed,
    queryFn: ({ signal }) => listAutomations({ signal }),
  });
  return (
    <div className="lm-page">
      <PageHeader
        title="Automations"
        subtitle="Safe, reviewable rules for reminders, categorization, and matching."
        actions={
          <Button icon="sparkles" onClick={() => navigate("/app/copilot")}>
            Ask Copilot
          </Button>
        }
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
            key={automation.automation_id ?? index}
            icon="automation"
            title={automation.name}
            subtitle={`${automation.schedule_kind} · ${automation.approval_mode}${automation.next_due_at ? ` · Next ${shortDate(automation.next_due_at)}` : ""}`}
            status={{
              label: automation.state,
              tone: automation.state === "active" ? "success" : "neutral",
            }}
          />
        ))}
      </DataCard>
    </div>
  );
}
