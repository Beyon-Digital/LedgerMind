import { useQuery } from "@tanstack/react-query";

import { Button, DataCard, PageHeader, RecordRow } from "@finops/ui";
import { accountingApi } from "../../lib/accounting-api";
import { stale, workspaceKeys } from "../../lib/query";
import { navigate } from "../../lib/router";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";

/** InboxPage — the server-side bounded pending feed (Copilot proposals,
 * review items). An API failure surfaces as an error, never an empty box. */
export function InboxPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const suggestions = useQuery({
    queryKey: workspaceKeys.suggestions(tenant),
    staleTime: stale.feed,
    queryFn: ({ signal }) => accountingApi.pendingSuggestions(50, { signal }),
  });
  const pending = (suggestions.data ?? []).filter((suggestion) => suggestion.status === "PENDING");
  return (
    <div className="lm-page">
      <PageHeader
        title="Inbox"
        subtitle="A quiet queue for overdue invoices, imports, approvals, and Copilot suggestions."
        actions={
          <Button icon="sparkles" onClick={() => navigate("/app/copilot")}>
            Ask Copilot
          </Button>
        }
      />
      <DataCard
        title="Needs attention"
        loading={suggestions.isLoading}
        error={suggestions.error ? { message: queryError(suggestions.error) } : null}
        onRetry={() => void suggestions.refetch()}
        empty={{
          title: "Nothing needs review",
          body: "Copilot proposals and approvals land here as they are created.",
        }}
      >
        {pending.map((suggestion, index) => (
          <RecordRow
            key={suggestion.id ?? index}
            icon="sparkles"
            title={`${suggestion.suggestion_type.replaceAll("_", " ")} suggestion`}
            subtitle={suggestion.proposed_amount ?? `Status · ${suggestion.status}`}
            trailingBottom={
              <button type="button" className="fu-link" onClick={() => navigate("/app/copilot")}>
                Ask Copilot
              </button>
            }
          />
        ))}
      </DataCard>
    </div>
  );
}
