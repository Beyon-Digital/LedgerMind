import { useQuery } from "@tanstack/react-query";

import { Button, TaskRow } from "@finops/ui";
import { accountingApi } from "../../lib/accounting-api";
import { stale, workspaceKeys } from "../../lib/query";
import { navigate } from "../../lib/router";
import { EmptyState, ErrorState } from "../common/States";
import type { Suggestion } from "@finops/api-client";

const TYPE_META: Record<
  string,
  { title: string; icon: "check" | "bank" | "receipt" | "document" | "automation"; href: string }
> = {
  journal_draft: {
    title: "Review a draft journal",
    icon: "document",
    href: "/app/tools/accounting",
  },
  reconciliation: { title: "Match a bank transaction", icon: "bank", href: "/app/money/bank" },
  automation: {
    title: "Review an automation run",
    icon: "automation",
    href: "/app/tools/automations",
  },
  document: { title: "Check an extracted document", icon: "document", href: "/app/money/evidence" },
  invoice: { title: "Review an invoice", icon: "receipt", href: "/app/money/incoming" },
  bill: { title: "Approve a bill", icon: "receipt", href: "/app/money/outgoing" },
};

/** Tasks — the universal WorkItem surface (handoff §2). One list across
 * bill approval, bank matching, expense review and period blockers; each
 * row links directly to its decision. Items come from the copilot
 * suggestions queue — the only pending-work read the perimeter serves
 * today; domain detail panels land with their lanes (Phases 3–5). */
export function TasksPage(): React.JSX.Element {
  const suggestions = useQuery({
    queryKey: workspaceKeys.suggestions(),
    staleTime: stale.feed,
    queryFn: ({ signal }) => accountingApi.pendingSuggestions(50, { signal }),
  });

  if (suggestions.isError) {
    return <ErrorState error={suggestions.error} onRetry={() => suggestions.refetch()} />;
  }

  const items = suggestions.data ?? [];

  return (
    <div className="lm-page">
      {items.length === 0 && !suggestions.isLoading ? (
        <EmptyState
          title="Nothing needs you right now"
          body="When something needs a decision — a bill to approve, a bank transaction to match — it shows up here."
          action={
            <Button variant="primary" size="md" onClick={() => navigate("/app/money")}>
              Go to Money
            </Button>
          }
        />
      ) : (
        <div style={{ display: "flex", flexDirection: "column", gap: 10 }}>
          {suggestions.isLoading
            ? [0, 1, 2].map((i) => (
                <div
                  key={i}
                  aria-hidden
                  style={{
                    height: 80,
                    borderRadius: 16,
                    background: "var(--lm-surface-secondary)",
                  }}
                />
              ))
            : items.map((s, i) => <TaskListRow key={s.id ?? `s-${i}`} suggestion={s} />)}
        </div>
      )}
    </div>
  );
}

function TaskListRow({ suggestion }: { suggestion: Suggestion }): React.JSX.Element {
  const meta = TYPE_META[suggestion.suggestion_type] ?? {
    title: "Review a suggestion",
    icon: "tasks" as const,
    href: "/app/tasks",
  };
  const payload = suggestion.payload ?? {};
  const why =
    typeof payload["title"] === "string"
      ? (payload["title"] as string)
      : typeof payload["description"] === "string"
        ? (payload["description"] as string)
        : undefined;
  const due = suggestion.created_at
    ? `Opened ${new Date(suggestion.created_at).toLocaleDateString()}`
    : undefined;
  return (
    <TaskRow
      icon={meta.icon}
      title={meta.title}
      subtitle={[why, due].filter(Boolean).join(" · ") || undefined}
      status={{ label: suggestion.status, tone: "info" }}
      amount={suggestion.proposed_amount ?? undefined}
      currency="₹"
      onClick={() => navigate(meta.href)}
    />
  );
}
