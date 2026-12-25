//! What waits for the person across every client they can open, newest first.
//! Opening a row switches to its workspace and goes to the record, or to that
//! workspace's Inbox when it is decided there. Nothing is decided from this
//! list: the person first sees the books it belongs to.

import React from "react";
import { RefreshControl, View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import { useInfiniteQuery, useQueryClient } from "@tanstack/react-query";
import {
  firmApi,
  formatAmount,
  needWhen,
  type FirmInboxItem,
} from "@finops/api-client";
import {
  Badge,
  Card,
  EmptyState,
  ErrorState,
  IconChip,
  Notice,
  NText,
  PaginationLoadMore,
  PressableScale,
  RowSkeleton,
  haptic,
  useTheme,
} from "@finops/ui-native";

import { ScreenShell } from "../../components/shell";
import { firmKeys, useFirms } from "../../lib/firm";
import { workspaceKeys } from "../../lib/query";
import { needIcon } from "../../lib/row-icons";
import { openRoute } from "../../lib/surface-routes";
import { queryError } from "../../lib/ui-hooks";
import { selectWorkspace } from "../../lib/workspace";

const PAGE_SIZE = 25;

function Waiting({
  item,
  onOpen,
}: {
  item: FirmInboxItem;
  onOpen: () => void;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <PressableScale
      scale="row"
      accessibilityRole="button"
      accessibilityLabel={`${item.title}, ${item.workspace.name}`}
      onPress={onOpen}
    >
      <Card>
        <View style={{ flexDirection: "row", gap: 12 }}>
          <IconChip icon={needIcon(item)} />
          <View style={{ flex: 1, minWidth: 0, gap: 2 }}>
            <NText variant="label" color={colors.textSecondary}>
              {item.workspace.name}
            </NText>
            <NText variant="strong" color={colors.textPrimary}>
              {item.title}
            </NText>
            {item.detail ? (
              <NText variant="small" color={colors.textSecondary}>
                {item.detail}
              </NText>
            ) : null}
            <NText variant="small" color={colors.textSecondary}>
              {item.waiting_reason.words}
            </NText>
            <NText variant="small" color={colors.textTertiary}>
              {[item.who, needWhen(item)].filter(Boolean).join(" · ")}
            </NText>
          </View>
          {item.amount ? (
            <NText
              variant="strong"
              color={colors.textPrimary}
              style={{ fontVariant: ["tabular-nums"] }}
            >
              {formatAmount(item.amount, item.currency)}
            </NText>
          ) : null}
        </View>
      </Card>
    </PressableScale>
  );
}

export function FirmInboxScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const client = useQueryClient();
  const params = useLocalSearchParams<{ firm?: string }>();
  const firms = useFirms();
  const firm =
    firms.data?.find((entry) => entry.id === params.firm) ?? firms.data?.[0];
  const firmId = firm?.id ?? "";
  const inbox = useInfiniteQuery({
    queryKey: firmKeys.inbox(firmId),
    // Someone may have decided a row since: read again on every visit.
    staleTime: 0,
    enabled: firmId !== "",
    initialPageParam: null as string | null,
    queryFn: ({ pageParam, signal }) =>
      firmApi.inbox(
        firmId,
        { limit: PAGE_SIZE, cursor: pageParam },
        { signal },
      ),
    getNextPageParam: (page) => page.next_cursor,
  });
  const items = inbox.data?.pages.flatMap((page) => page.items) ?? [];
  const count = inbox.data?.pages.at(-1)?.count ?? 0;

  const open = (item: FirmInboxItem) => {
    haptic.selection();
    selectWorkspace(item.workspace.tenant_id);
    // The membership may be newer than the list the switcher last read.
    void client.invalidateQueries({ queryKey: workspaceKeys.tenants() });
    router.push((openRoute(item.open) ?? "/tasks") as never);
  };

  const failed = firms.error ?? (items.length === 0 ? inbox.error : null);
  return (
    <ScreenShell
      route="/firm"
      title="Firm inbox"
      scrollProps={{
        refreshControl: (
          <RefreshControl
            refreshing={inbox.isRefetching && !inbox.isFetchingNextPage}
            onRefresh={() => void inbox.refetch()}
            tintColor={colors.accentDefault}
          />
        ),
      }}
    >
      {failed ? (
        <ErrorState
          title="Couldn’t load the firm inbox"
          body={queryError(failed)}
          onRetry={() => void (firms.error ? firms : inbox).refetch()}
        />
      ) : firms.isPending || (firmId !== "" && inbox.isPending) ? (
        <View accessibilityLabel="Loading the firm inbox">
          <RowSkeleton />
          <RowSkeleton />
          <RowSkeleton />
        </View>
      ) : items.length === 0 ? (
        <EmptyState
          icon="inbox"
          title={
            firm ? "Nothing waiting in any client" : "You are not in a firm"
          }
        />
      ) : (
        <View style={{ gap: 10 }}>
          <View style={{ alignSelf: "flex-end" }}>
            <Badge tone="neutral">{`${count} waiting`}</Badge>
          </View>
          {items.map((item) => (
            // A key is unique in its own workspace only.
            <Waiting
              key={`${item.workspace.tenant_id}/${item.key}`}
              item={item}
              onOpen={() => open(item)}
            />
          ))}
          {inbox.isFetchNextPageError ? (
            <Notice tone="danger">Couldn’t load more.</Notice>
          ) : null}
          <PaginationLoadMore
            hasMore={inbox.hasNextPage}
            pending={inbox.isFetchingNextPage}
            onLoadMore={() => void inbox.fetchNextPage()}
            label="Show more"
          />
        </View>
      )}
    </ScreenShell>
  );
}
