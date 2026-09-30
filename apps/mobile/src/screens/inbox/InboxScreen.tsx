import React from "react";
import { useRouter } from "expo-router";
import { useQuery } from "@tanstack/react-query";
import { DataCard, ListRow } from "@finops/ui-native";

import { accountingApi, type Suggestion } from "../../lib/api";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate } from "../../lib/ui-hooks";
import { ScreenShell } from "../../components/shell";

function suggestionTitle(s: Suggestion): string {
  const payload = (s.payload ?? {}) as Record<string, unknown>;
  const title = payload.title ?? payload.description ?? payload.label;
  return typeof title === "string" && title
    ? title
    : s.suggestion_type.replace(/_/g, " ");
}

export function InboxScreen(): React.JSX.Element {
  const router = useRouter();
  const suggestions = useQuery({
    queryKey: workspaceKeys.suggestions(),
    queryFn: ({ signal }) => accountingApi.pendingSuggestions(50, { signal }),
    staleTime: stale.feed,
  });

  return (
    <ScreenShell title="Inbox">
      <DataCard
        title="Needs your attention"
        subtitle="Copilot suggestions awaiting review"
        loading={suggestions.isPending}
        error={
          suggestions.error ? { message: queryError(suggestions.error) } : null
        }
        onRetry={() => void suggestions.refetch()}
        empty={{
          title: "All clear",
          body: "New suggestions from Copilot land here when transactions need a decision.",
        }}
      >
        {(suggestions.data ?? []).map((s, i) => (
          <ListRow
            key={s.id ?? `${s.suggestion_type}-${i}`}
            title={suggestionTitle(s)}
            subtitle={
              s.created_at
                ? shortDate(s.created_at)
                : s.suggestion_type.replace(/_/g, " ")
            }
            status={{ label: s.status, tone: "warning" }}
            amount={s.proposed_amount ?? undefined}
            onPress={() => router.push("/copilot" as never)}
          />
        ))}
      </DataCard>
    </ScreenShell>
  );
}
