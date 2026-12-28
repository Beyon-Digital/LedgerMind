//! Chat history: a sheet over Copilot. Picking one opens it underneath.

import React from "react";
import { View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import {
  Button,
  Card,
  EmptyState,
  ListRow,
  PaginationLoadMore,
} from "@finops/ui-native";

import { ScreenShell } from "../../components/shell";
import { RowsSkeleton } from "../../components/skeletons";
import { chooseChat } from "../../lib/chat-choice";
import { useCopilotConversations } from "../../lib/copilot-hooks";
import { queryError, shortDate } from "../../lib/ui-hooks";

export function ChatsScreen(): React.JSX.Element {
  const router = useRouter();
  const { current } = useLocalSearchParams<{ current?: string }>();
  const conversations = useCopilotConversations();
  const items =
    conversations.data?.pages.flatMap((page) => page.conversations) ?? [];

  const open = (id: string) => {
    chooseChat(id);
    router.back();
  };

  return (
    <ScreenShell
      route="/chats"
      title="Chats"
      headerAction={{
        icon: "close",
        label: "Close",
        onPress: () => router.back(),
      }}
    >
      {conversations.isLoading ? (
        <RowsSkeleton label="Loading your chats" rows={6} />
      ) : null}
      {conversations.error ? (
        <EmptyState
          icon="refresh"
          title="Couldn't load your chats"
          body={queryError(conversations.error)}
          action={
            <Button size="sm" onPress={() => void conversations.refetch()}>
              Retry
            </Button>
          }
        />
      ) : null}
      {!conversations.isLoading && !conversations.error && !items.length ? (
        <EmptyState icon="message" title="No chats yet" />
      ) : null}
      {items.length ? (
        <Card>
          <View>
            {items.map((item) => (
              <ListRow
                key={item.id}
                icon="message"
                title={item.title ?? "Conversation"}
                subtitle={
                  item.updated_at ? shortDate(item.updated_at) : undefined
                }
                status={
                  item.id === current
                    ? { label: "Open", tone: "accent" }
                    : undefined
                }
                onPress={() => open(item.id)}
              />
            ))}
          </View>
        </Card>
      ) : null}
      <PaginationLoadMore
        hasMore={conversations.hasNextPage}
        pending={conversations.isFetchingNextPage}
        onLoadMore={() => void conversations.fetchNextPage()}
        label="Load older"
      />
    </ScreenShell>
  );
}
