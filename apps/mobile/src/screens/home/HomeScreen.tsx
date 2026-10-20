import React from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";
import { useQuery } from "@tanstack/react-query";
import {
  Badge,
  Button,
  Card,
  EmptyState,
  MoneyText,
  NText,
  Notice,
  TaskRow,
  useTheme,
} from "@finops/ui-native";

import { accountingApi, type Overview, type Suggestion } from "../../lib/api";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { ScreenShell } from "../../components/shell";

/** Home — "what money is visible, what needs a decision, what can I do
 * next?" One prominent money summary first (phone scale), then quick
 * actions and the attention list. Amounts are Monetary_Strings verbatim. */
export function HomeScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const tenant = useActiveTenant();
  const overview = useQuery<Overview>({
    queryKey: workspaceKeys.overview(tenant),
    queryFn: ({ signal }) => accountingApi.overview({ signal }),
    staleTime: stale.overview,
  });
  const suggestions = useQuery<Suggestion[]>({
    queryKey: workspaceKeys.suggestions(tenant),
    queryFn: ({ signal }) => accountingApi.pendingSuggestions(8, { signal }),
    staleTime: stale.feed,
  });

  const data = overview.data;
  const attention = suggestions.data ?? [];

  return (
    <ScreenShell title="Home">
      <Card>
        <NText variant="small" color={colors.textSecondary}>
          Money you can see
        </NText>
        <MoneyText
          amount={data?.total_assets ?? "—"}
          variant="money"
          style={{ marginTop: 4 }}
        />
        <NText
          variant="small"
          color={colors.textTertiary}
          style={{ marginTop: 2 }}
        >
          Total assets across the active book
        </NText>
        <View style={{ flexDirection: "row", gap: 24, marginTop: 14 }}>
          <View>
            <NText variant="small" color={colors.textSecondary}>
              Coming in
            </NText>
            <MoneyText amount={data?.receivables ?? "—"} variant="label" />
          </View>
          <View>
            <NText variant="small" color={colors.textSecondary}>
              Going out
            </NText>
            <MoneyText amount={data?.payables ?? "—"} variant="label" />
          </View>
        </View>
      </Card>
      {overview.error ? (
        <Notice tone="danger">{queryError(overview.error)}</Notice>
      ) : null}

      <View style={{ gap: 10 }}>
        <Button
          variant="primary"
          icon="receipt"
          size="lg"
          onPress={() => router.push("/money/invoices/new" as never)}
        >
          Create an invoice
        </Button>
        <Button
          variant="secondary"
          size="lg"
          icon="money"
          onPress={() => router.push("/money/receipts/new" as never)}
        >
          Record money received
        </Button>
        <Button
          variant="secondary"
          size="lg"
          icon="upload"
          onPress={() => router.push("/money/documents/new" as never)}
        >
          Add a document
        </Button>
      </View>

      <View style={{ flexDirection: "row", alignItems: "center", gap: 8 }}>
        <NText variant="heading" color={colors.textPrimary} style={{ flex: 1 }}>
          Needs a decision
        </NText>
        {attention.length > 0 ? (
          <Badge tone="accent">{attention.length}</Badge>
        ) : null}
      </View>
      {suggestions.error ? (
        <View style={{ gap: 8 }}>
          <Notice tone="warning">
            Your tasks couldn’t load. {queryError(suggestions.error)}
          </Notice>
          <Button
            variant="secondary"
            onPress={() => void suggestions.refetch()}
          >
            Retry tasks
          </Button>
        </View>
      ) : attention.length === 0 && !suggestions.isPending ? (
        <Card>
          <EmptyState
            illustration="tasks"
            title="Everything is in hand"
            body="Reviews and approvals will appear here when they need your attention."
            action={
              <Button
                variant="ghost"
                onPress={() => router.push("/money/documents/new" as never)}
              >
                Add a document
              </Button>
            }
          />
        </Card>
      ) : (
        attention
          .slice(0, 4)
          .map((s, i) => (
            <TaskRow
              key={s.id ?? `s-${i}`}
              icon="check"
              title={suggestionTitle(s)}
              status={{ label: s.status, tone: "info" }}
              onPress={() => router.push("/tasks" as never)}
            />
          ))
      )}
    </ScreenShell>
  );
}

function suggestionTitle(s: Suggestion): string {
  const titles: Record<string, string> = {
    journal_draft: "Review a draft entry",
    reconciliation: "Match a bank transaction",
    automation: "Review an automation run",
    document: "Check a document",
  };
  return titles[s.suggestion_type] ?? "Review a suggestion";
}
