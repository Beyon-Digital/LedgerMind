import { useQuery } from "@tanstack/react-query";

import { Button, Notice, TaskRow } from "@finops/ui";
import { accountingApi } from "../../lib/accounting-api";
import { stale, workspaceKeys } from "../../lib/query";
import { navigate } from "../../lib/router";
import { EmptyState, ErrorState } from "../common/States";
import { listApprovals, type ApprovalRow } from "../payments/paymentsLib";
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

const CURRENCY_SYMBOL: Record<string, string> = {
  INR: "₹",
  USD: "$",
  EUR: "€",
  GBP: "£",
};

function currencySymbol(code: string | null): string | undefined {
  if (!code) return undefined;
  return CURRENCY_SYMBOL[code] ?? `${code} `;
}

/** Where a workflow approval row's decision lives — bills open their own
 * detail surface, payments land on the queue, everything else falls back
 * to the payments queue (the only approval list the perimeter serves). */
function approvalMeta(a: ApprovalRow): {
  title: string;
  icon: "check" | "receipt" | "money";
  href: string;
} {
  if (a.operation.startsWith("payments.") || a.source_kind === "payment_intents") {
    return { title: "Approve a payment", icon: "money", href: "/app/money/payments/queue" };
  }
  if (a.operation.startsWith("payables.bill.") || a.source_kind === "ap_bills") {
    return {
      title: "Approve a bill",
      icon: "receipt",
      href: a.source_id ? `/app/money/bills/${a.source_id}` : "/app/money/bills",
    };
  }
  return {
    title: `Approve ${a.operation}`,
    icon: "check",
    href: "/app/money/payments/queue",
  };
}

/** Tasks — the universal WorkItem surface (handoff §2). One list across
 * workflow approvals waiting on a decision plus the copilot suggestions
 * queue (bank matching, drafts, reviews); each row links directly to its
 * decision surface. */
export function TasksPage(): React.JSX.Element {
  const suggestions = useQuery({
    queryKey: workspaceKeys.suggestions(),
    staleTime: stale.feed,
    queryFn: ({ signal }) => accountingApi.pendingSuggestions(50, { signal }),
  });
  const approvals = useQuery({
    queryKey: workspaceKeys.approvals("REQUESTED"),
    staleTime: stale.feed,
    queryFn: ({ signal }) => listApprovals("REQUESTED", { signal }),
  });

  const approvalRows = approvals.data?.items ?? [];
  const suggestionRows = suggestions.data ?? [];
  const loading = suggestions.isLoading || approvals.isLoading;
  const partialError =
    (approvals.isError && !suggestions.isError) || (!approvals.isError && suggestions.isError)
      ? ((approvals.error ?? suggestions.error) as unknown)
      : null;

  if (suggestions.isError && approvals.isError) {
    return (
      <ErrorState
        error={suggestions.error}
        onRetry={() => {
          void suggestions.refetch();
          void approvals.refetch();
        }}
      />
    );
  }

  const empty = approvalRows.length === 0 && suggestionRows.length === 0;

  return (
    <div className="lm-page">
      {partialError ? (
        <Notice
          tone="warning"
          action={
            <Button
              variant="ghost"
              size="sm"
              onClick={() => {
                void suggestions.refetch();
                void approvals.refetch();
              }}
            >
              Retry tasks
            </Button>
          }
        >
          Some tasks couldn’t load. The available tasks are shown below.
        </Notice>
      ) : null}
      {empty && !loading && !partialError ? (
        <EmptyState
          illustration="tasks"
          title="You’re all caught up"
          body="Bills to approve, bank transactions to match, and document reviews will appear here when they need your attention."
          action={
            <Button variant="primary" size="md" onClick={() => navigate("/app/money")}>
              Go to Money
            </Button>
          }
        />
      ) : (
        <div style={{ display: "flex", flexDirection: "column", gap: 10 }}>
          {loading && empty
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
            : null}
          {approvalRows.map((a) => (
            <ApprovalTaskRow key={a.approval_id} approval={a} />
          ))}
          {suggestionRows.map((s, i) => (
            <TaskListRow key={s.id ?? `s-${i}`} suggestion={s} />
          ))}
        </div>
      )}
    </div>
  );
}

function ApprovalTaskRow({ approval }: { approval: ApprovalRow }): React.JSX.Element {
  const meta = approvalMeta(approval);
  const subtitle = [
    approval.source_kind,
    approval.expires_at ? `Due ${new Date(approval.expires_at).toLocaleDateString()}` : null,
  ]
    .filter(Boolean)
    .join(" · ");
  return (
    <TaskRow
      icon={meta.icon}
      title={meta.title}
      subtitle={subtitle || undefined}
      status={{ label: "Requested", tone: "warning" }}
      amount={approval.amount ?? undefined}
      currency={currencySymbol(approval.currency)}
      onClick={() => navigate(meta.href)}
    />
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
