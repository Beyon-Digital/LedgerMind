import React from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";
import { useQuery } from "@tanstack/react-query";
import {
  Button,
  EmptyState,
  Notice,
  RowSkeleton,
  TaskRow,
} from "@finops/ui-native";
import type { IconName } from "@finops/icons";

import { accountingApi, type Suggestion } from "../../lib/api";
import { copilotApi } from "../../lib/copilot-api";
import { listApprovals, type ApprovalRow } from "../../lib/payments";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { ScreenShell } from "../../components/shell";
import { triggerTaskRow } from "./trigger-rows";

const TYPE_META: Record<
  string,
  { title: string; icon: IconName; route: string }
> = {
  journal_draft: {
    title: "Review a draft journal",
    icon: "accounting",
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
    icon: "documents",
    route: "/money/evidence",
  },
  invoice: {
    title: "Review an invoice",
    icon: "receipt",
    route: "/money/incoming",
  },
  bill: { title: "Approve a bill", icon: "receipt", route: "/money/bills" },
};

const CURRENCY_SYMBOL: Record<string, string> = {
  INR: "₹",
  USD: "$",
  EUR: "€",
  GBP: "£",
};

function currencySymbol(code: string | null | undefined): string {
  return code ? (CURRENCY_SYMBOL[code] ?? `${code} `) : "";
}

/** Where a workflow approval row's decision lives — bills open their own
 * detail surface, payments land on the payments queue. */
function approvalMeta(a: ApprovalRow): {
  title: string;
  icon: IconName;
  route: string;
} {
  if (
    a.operation.startsWith("payments.") ||
    a.source_kind === "payment_intents"
  ) {
    return { title: "Approve a payment", icon: "payments", route: "/payments" };
  }
  if (
    a.operation.startsWith("payables.bill.") ||
    a.source_kind === "ap_bills"
  ) {
    return {
      title: "Approve a bill",
      icon: "receipt",
      route: a.source_id ? `/money/bills/${a.source_id}` : "/money/bills",
    };
  }
  return { title: `Approve ${a.operation}`, icon: "check", route: "/payments" };
}

/** Tasks — the universal WorkItem list: workflow approvals waiting on a
 * decision, the copilot suggestions queue (bank matching, drafts, reviews) and
 * the automatic AI runs that need a person (a draft to review, a task that
 * failed, a draft that expired unreviewed); each row links to its decision
 * surface. */
export function TasksScreen(): React.JSX.Element {
  const router = useRouter();
  const tenant = useActiveTenant();
  const suggestions = useQuery<Suggestion[]>({
    queryKey: workspaceKeys.suggestions(tenant),
    queryFn: ({ signal }) => accountingApi.pendingSuggestions(50, { signal }),
    staleTime: stale.feed,
  });
  const approvals = useQuery({
    queryKey: [...workspaceKeys.suggestions(tenant), "approvals", "REQUESTED"],
    queryFn: ({ signal }) => listApprovals("REQUESTED", { signal }),
    staleTime: stale.feed,
  });
  const triggerRuns = useQuery({
    queryKey: workspaceKeys.copilotTriggerRuns(tenant),
    queryFn: ({ signal }) => copilotApi.triggerRunsNeedingAttention({ signal }),
    staleTime: stale.feed,
  });

  const approvalRows = approvals.data?.items ?? [];
  const suggestionRows = suggestions.data ?? [];
  const triggerRows = (triggerRuns.data ?? []).flatMap(
    (run) => triggerTaskRow(run) ?? [],
  );
  const anyError = (suggestions.error ??
    approvals.error ??
    triggerRuns.error) as unknown;
  const empty =
    approvalRows.length === 0 &&
    suggestionRows.length === 0 &&
    triggerRows.length === 0;
  const loading =
    suggestions.isPending || approvals.isPending || triggerRuns.isPending;

  return (
    <ScreenShell title="Tasks">
      {anyError ? (
        <View style={{ gap: 8 }}>
          <Notice tone="warning">
            Some tasks couldn’t load. {queryError(anyError)}
          </Notice>
          <Button
            variant="secondary"
            onPress={() => {
              void suggestions.refetch();
              void approvals.refetch();
              void triggerRuns.refetch();
            }}
          >
            Retry tasks
          </Button>
        </View>
      ) : null}
      {loading && empty ? (
        <View accessibilityLabel="Loading tasks" style={{ gap: 10 }}>
          <RowSkeleton />
          <RowSkeleton />
          <RowSkeleton />
        </View>
      ) : null}
      {empty && !loading && !anyError ? (
        <EmptyState
          illustration="tasks"
          title="You’re all caught up"
          body="Bills to approve, bank transactions to match, and document reviews will appear here when they need your attention."
        />
      ) : null}
      <View style={{ gap: 10 }}>
        {approvalRows.map((a) => {
          const meta = approvalMeta(a);
          const subtitle = [
            a.source_kind,
            a.expires_at
              ? `Due ${new Date(a.expires_at).toLocaleDateString()}`
              : null,
          ]
            .filter(Boolean)
            .join(" · ");
          return (
            <TaskRow
              key={a.approval_id}
              icon={meta.icon}
              title={meta.title}
              subtitle={subtitle || undefined}
              status={{ label: "Requested", tone: "warning" }}
              amount={
                a.amount
                  ? `${currencySymbol(a.currency)}${a.amount}`
                  : undefined
              }
              onPress={() => router.push(meta.route as never)}
            />
          );
        })}
        {triggerRows.map((row) => (
          <TaskRow
            key={row.key}
            icon={row.icon}
            title={row.title}
            subtitle={row.subtitle}
            status={row.status}
            onPress={() => router.push(row.route as never)}
          />
        ))}
        {suggestionRows.map((s, i) => {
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
