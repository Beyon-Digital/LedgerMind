import React from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";
import { useQuery } from "@tanstack/react-query";
import { Button, EmptyState, Notice, TaskRow } from "@finops/ui-native";
import type { IconName } from "@finops/icons";

import { accountingApi, type Suggestion } from "../../lib/api";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { ScreenShell } from "../../components/shell";

const TYPE_META: Record<
  string,
  { title: string; icon: IconName; route: string }
> = {
  journal_draft: {
    title: "Review a draft journal",
    icon: "document",
    route: "/accounting/accounts",
  },
  reconciliation: {
    title: "Match a bank transaction",
    icon: "bank",
    route: "/banking",
  },
  automation: {
    title: "Review an automation run",
    icon: "automation",
    route: "/automations",
  },
  document: {
    title: "Check an extracted document",
    icon: "document",
    route: "/money/evidence",
  },
  invoice: {
    title: "Review an invoice",
    icon: "receipt",
    route: "/money/incoming",
  },
  bill: { title: "Approve a bill", icon: "receipt", route: "/money/bills" },
};

/** Tasks — the universal WorkItem list: one queue across bills, bank
 * matching and reviews, each row links to its decision surface. */
export function TasksScreen(): React.JSX.Element {
  const router = useRouter();
  const tenant = useActiveTenant();
  const suggestions = useQuery<Suggestion[]>({
    queryKey: workspaceKeys.suggestions(tenant),
    queryFn: ({ signal }) => accountingApi.pendingSuggestions(50, { signal }),
    staleTime: stale.feed,
  });

  return (
    <ScreenShell title="Tasks">
      {suggestions.error ? (
        <Notice tone="danger">{queryError(suggestions.error)}</Notice>
      ) : null}
      {!suggestions.error &&
      (suggestions.data ?? []).length === 0 &&
      !suggestions.isPending ? (
        <EmptyState
          title="Nothing needs you right now"
          body="When something needs a decision — a bill to approve, a bank transaction to match — it shows up here."
        />
      ) : null}
      <View style={{ gap: 10 }}>
        {(suggestions.data ?? []).map((s, i) => {
          const meta = TYPE_META[s.suggestion_type] ?? {
            title: "Review a suggestion",
            icon: "tasks" as IconName,
            route: "/tasks",
          };
          const payload = s.payload ?? {};
          const why =
            typeof payload["title"] === "string"
              ? (payload["title"] as string)
              : typeof payload["description"] === "string"
                ? (payload["description"] as string)
                : undefined;
          return (
            <TaskRow
              key={s.id ?? `s-${i}`}
              icon={meta.icon}
              title={meta.title}
              subtitle={why}
              status={{ label: s.status, tone: "info" }}
              amount={s.proposed_amount ?? undefined}
              onPress={() => router.push(meta.route as never)}
            />
          );
        })}
      </View>
      <Button
        variant="secondary"
        size="md"
        onPress={() => router.push("/money" as never)}
      >
        Go to Money
      </Button>
    </ScreenShell>
  );
}
