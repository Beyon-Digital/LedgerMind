import { useQuery } from "@tanstack/react-query";

import { Badge, Button, EmptyState, Icon, MoneyText, Notice, TaskRow, Text } from "@finops/ui";
import { Card, ErrorState } from "../common/States";
import { accountingApi } from "../../lib/accounting-api";
import { stale, workspaceKeys } from "../../lib/query";
import { navigate } from "../../lib/router";
import { displayMoney } from "../../lib/finance";

/** Home — "what money is visible, what needs a decision, what can I do
 * next?" (handoff §2). Reads: reporting overview aggregate + pending
 * suggestions. Amounts render as exact Monetary_Strings via displayMoney
 * — never derived client-side. */
export function HomePage(): React.JSX.Element {
  const overview = useQuery({
    queryKey: workspaceKeys.overview(),
    staleTime: stale.overview,
    queryFn: ({ signal }) => accountingApi.overview({ signal }),
  });
  const suggestions = useQuery({
    queryKey: workspaceKeys.suggestions(),
    staleTime: stale.feed,
    queryFn: ({ signal }) => accountingApi.pendingSuggestions(8, { signal }),
  });

  if (overview.isError) {
    return <ErrorState error={overview.error} onRetry={() => overview.refetch()} />;
  }
  const data = overview.data;
  const attention = suggestions.data ?? [];

  return (
    <div className="lm-page">
      <div className="lm-grid-2">
        <Card>
          <Text variant="small" color="secondary">
            Money you can see
          </Text>
          <MoneyText
            amount={displayMoney(data?.total_assets)}
            variant="money"
            style={{ display: "block", marginTop: 6 }}
          />
          <Text variant="small" color="tertiary" style={{ marginTop: 4 }}>
            Total assets across the active book
          </Text>
          <div
            style={{
              display: "flex",
              gap: 24,
              marginTop: 20,
              paddingTop: 16,
              borderTop: "1px solid var(--lm-border-default)",
              flexWrap: "wrap",
            }}
          >
            <div>
              <Text variant="small" color="secondary" as="p">
                Coming in
              </Text>
              <MoneyText amount={displayMoney(data?.receivables)} variant="strong" />
              <Text variant="small" color="tertiary" as="p">
                {data?.receivable_count ?? 0} open
              </Text>
            </div>
            <div>
              <Text variant="small" color="secondary" as="p">
                Going out
              </Text>
              <MoneyText amount={displayMoney(data?.payables)} variant="strong" />
              <Text variant="small" color="tertiary" as="p">
                {data?.payable_count ?? 0} open
              </Text>
            </div>
            <div>
              <Text variant="small" color="secondary" as="p">
                Net income
              </Text>
              <MoneyText amount={displayMoney(data?.net_income)} variant="strong" />
            </div>
          </div>
        </Card>
        <Card>
          <Text variant="heading" color="primary">
            Quick actions
          </Text>
          <Text variant="small" color="secondary" as="p" style={{ marginTop: 4 }}>
            Start with a sale, a receipt, or the paperwork.
          </Text>
          <div style={{ display: "flex", flexDirection: "column", gap: 10, marginTop: 14 }}>
            <Button variant="primary" size="lg" onClick={() => navigate("/app/money/invoices/new")}>
              <Icon name="receipt" />
              Create an invoice
            </Button>
            <Button
              variant="secondary"
              size="lg"
              onClick={() => navigate("/app/money/receipts/new")}
            >
              <Icon name="money" />
              Record money received
            </Button>
            <Button
              variant="secondary"
              size="lg"
              onClick={() => navigate("/app/money/documents/new")}
            >
              <Icon name="upload" />
              Add a document
            </Button>
            <Button variant="ghost" size="lg" onClick={() => navigate("/app/ask")}>
              <Icon name="ask" />
              Ask LedgerMind
            </Button>
          </div>
        </Card>
      </div>

      <section>
        <div style={{ display: "flex", alignItems: "center", gap: 10, marginBottom: 12 }}>
          <Text variant="heading" color="primary">
            Needs a decision
          </Text>
          {attention.length > 0 ? <Badge tone="accent">{attention.length}</Badge> : null}
          <span style={{ flex: 1 }} />
          <Button variant="ghost" size="sm" onClick={() => navigate("/app/tasks")}>
            All tasks
          </Button>
        </div>
        {suggestions.isError ? (
          <Notice
            tone="warning"
            action={
              <Button variant="ghost" size="sm" onClick={() => void suggestions.refetch()}>
                Retry tasks
              </Button>
            }
          >
            Your tasks couldn’t load. Refresh this list to check for decisions.
          </Notice>
        ) : attention.length === 0 && !suggestions.isLoading ? (
          <Card>
            <EmptyState
              illustration="tasks"
              title="Everything is in hand"
              body="Reviews and approvals will appear here when they need your attention."
              action={
                <Button variant="ghost" onClick={() => navigate("/app/money/documents/new")}>
                  Add a document
                </Button>
              }
            />
          </Card>
        ) : (
          <div style={{ display: "flex", flexDirection: "column", gap: 10 }}>
            {attention.slice(0, 4).map((s, i) => (
              <TaskRow
                key={s.id ?? `suggestion-${i}`}
                icon="check"
                title={suggestionTitle(s.suggestion_type)}
                subtitle={suggestionDetail(s)}
                status={{ label: s.status, tone: "info" }}
                onClick={() => navigate("/app/tasks")}
              />
            ))}
          </div>
        )}
      </section>
    </div>
  );
}

function suggestionTitle(kind: string): string {
  const titles: Record<string, string> = {
    journal_draft: "Review a draft entry",
    reconciliation: "Match a bank transaction",
    automation: "Review an automation run",
    document: "Check a document",
  };
  return titles[kind] ?? "Review a suggestion";
}

function suggestionDetail(s: {
  proposed_amount?: string | null;
  created_at?: string | null;
}): string {
  const bits: string[] = [];
  if (s.proposed_amount) bits.push(displayMoney(s.proposed_amount));
  if (s.created_at) bits.push(new Date(s.created_at).toLocaleDateString());
  return bits.join(" · ");
}
