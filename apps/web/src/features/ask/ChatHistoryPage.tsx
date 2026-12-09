import { ChevronRight, SquarePen } from "@finops/ui/icons";
import { PageHeader } from "@finops/ui";
import { Badge, Button, EmptyState, IconChip, InlineError, Skeleton } from "@finops/ui/primitives";

import { HeaderAction } from "../../app/HeaderAction";
import { useCopilotConversations } from "../../lib/copilot-hooks";
import { Link, navigate } from "../../lib/router";
import { queryError, shortDate } from "../../lib/ui-hooks";

/** screen.chat-history: every Copilot thread with its last activity, opening
 * the thread back at /app/ask. */
export function ChatHistoryPage(): React.JSX.Element {
  const conversations = useCopilotConversations(50);
  const items = conversations.data?.pages.flatMap((p) => p.conversations) ?? [];
  const newChat = () => navigate("/app/ask");

  return (
    <div className="font-spec mx-auto flex w-full max-w-reading flex-col gap-6 text-text">
      <PageHeader
        title="Chat history"
        actions={<HeaderAction icon={SquarePen} label="New chat" onClick={newChat} primary />}
      />
      {conversations.isLoading ? (
        <div role="status" aria-label="Loading chats" className="flex flex-col gap-2">
          <Skeleton className="h-11" />
          <Skeleton className="h-11" />
          <Skeleton className="h-11" />
        </div>
      ) : null}
      {conversations.error ? (
        <InlineError
          message={`Chats could not load. ${queryError(conversations.error)}`}
          action={
            <Button size="compact" onClick={() => void conversations.refetch()}>
              Try again
            </Button>
          }
        />
      ) : null}
      {!conversations.isLoading && !conversations.error && items.length === 0 ? (
        <EmptyState icon="message" message="No chats yet." />
      ) : null}
      {items.length > 0 ? (
        <ul className="flex flex-col">
          {items.map((item) => (
            <li key={item.id} className="border-b border-border">
              <Link
                href={`/app/ask?conversation=${encodeURIComponent(item.id)}`}
                data-slot="chat-row"
                className="flex min-h-11 items-center gap-3 rounded-md px-3 py-2 hover:bg-surface-2"
              >
                <IconChip
                  icon={item.archived_at ? "documents" : "message"}
                  size="sm"
                  tone={item.archived_at ? "muted" : "accent"}
                />
                <span className="min-w-0 flex-1 truncate text-sm">
                  {item.title ?? "Conversation"}
                </span>
                {item.archived_at ? <Badge>Archived</Badge> : null}
                {item.updated_at ? (
                  <span className="shrink-0 text-xs text-text-3">
                    Updated {shortDate(item.updated_at)}
                  </span>
                ) : null}
                <ChevronRight aria-hidden="true" className="size-4 shrink-0 stroke-icon" />
              </Link>
            </li>
          ))}
        </ul>
      ) : null}
      {conversations.hasNextPage ? (
        <Button
          className="self-start"
          disabled={conversations.isFetchingNextPage}
          onClick={() => void conversations.fetchNextPage()}
        >
          Load older
        </Button>
      ) : null}
    </div>
  );
}
