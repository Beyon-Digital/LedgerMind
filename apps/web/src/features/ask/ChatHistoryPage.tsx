import { Button, EmptyState, PageHeader, RecordRow, Spinner, Text } from "@finops/ui";

import { useCopilotConversations } from "../../lib/copilot-hooks";
import { navigate } from "../../lib/router";
import { shortDate } from "../../lib/ui-hooks";
import { Card, ErrorState } from "../common/States";

/** screen.chat-history — workspace layout. The conversations ledger:
 * every Ask thread with its last activity, opening the thread back at /app/ask. */
export function ChatHistoryPage(): React.JSX.Element {
  const conversations = useCopilotConversations(50);
  const items = conversations.data?.pages.flatMap((p) => p.conversations) ?? [];

  return (
    <div className="lm-page">
      <PageHeader
        title="Chat history"
        subtitle="Every Ask conversation — reopen one to keep going."
        actions={
          <Button size="sm" icon="sparkles" onClick={() => navigate("/app/ask")}>
            New conversation
          </Button>
        }
      />
      {conversations.isLoading ? <Spinner /> : null}
      {conversations.error ? <ErrorState error={conversations.error} /> : null}
      {!conversations.isLoading && !conversations.error && items.length === 0 ? (
        <Card>
          <EmptyState
            icon="sparkles"
            title="No conversations yet"
            body="Ask LedgerMind about money in, money out, or what needs your decision — the thread lands here."
            action={
              <Button size="sm" onClick={() => navigate("/app/ask")}>
                Ask LedgerMind
              </Button>
            }
          />
        </Card>
      ) : null}
      {items.length > 0 ? (
        <Card style={{ padding: 8 }}>
          {items.map((item) => (
            <RecordRow
              key={item.id}
              icon="sparkles"
              title={item.title ?? "Conversation"}
              subtitle={item.updated_at ? `Updated ${shortDate(item.updated_at)}` : undefined}
              status={item.archived_at ? { label: "Archived", tone: "neutral" } : undefined}
              style={{ minHeight: 48 }}
              onClick={() => navigate(`/app/ask?conversation=${encodeURIComponent(item.id)}`)}
            />
          ))}
          {conversations.hasNextPage ? (
            <div style={{ padding: "8px 4px" }}>
              <Button
                size="sm"
                variant="secondary"
                onClick={() => void conversations.fetchNextPage()}
              >
                Load older
              </Button>
            </div>
          ) : null}
        </Card>
      ) : null}
      {items.length > 0 ? (
        <Text variant="caption" color="tertiary">
          Conversations are workspace-scoped — switching workspaces switches this list too.
        </Text>
      ) : null}
    </div>
  );
}
