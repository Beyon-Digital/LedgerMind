//! What the sales screens share: the native list with its loading, error, empty
//! and refresh states, the one-line confirmation, and a command with its
//! attempt key and refusal sentence.

import React, { useRef, useState } from "react";
import { Alert, RefreshControl, ScrollView, View } from "react-native";
import { useMutation } from "@tanstack/react-query";
import {
  EmptyState,
  ErrorState,
  NativeHost,
  NativeList,
  NativeRow,
  RowSkeleton,
} from "@finops/ui-native";
import type { IconName } from "@finops/icons";

import { attemptKey } from "../../lib/attempt-key";
import { outcomeUnknown, salesRefusal } from "../../lib/sales";
import { queryError } from "../../lib/ui-hooks";

export interface ListQuery {
  isPending: boolean;
  isError: boolean;
  error: unknown;
  isRefetching: boolean;
  hasNextPage: boolean;
  isFetchingNextPage: boolean;
  fetchNextPage: () => unknown;
  refetch: () => unknown;
}

export function SalesList({
  query,
  count,
  noun,
  filtered = false,
  icon,
  emptyAction,
  onRefresh,
  children,
}: {
  query: ListQuery;
  count: number;
  /** What the rows are, plural and lower case. */
  noun: string;
  filtered?: boolean;
  icon: IconName;
  emptyAction?: React.ReactNode;
  onRefresh: () => Promise<void>;
  /** The `NativeRow`s. */
  children: React.ReactNode;
}): React.JSX.Element {
  if (query.isError && count === 0) {
    return (
      <ErrorState
        title={`Couldn’t load ${noun}`}
        body={queryError(query.error)}
        onRetry={() => void onRefresh()}
      />
    );
  }
  if (query.isPending) {
    return (
      <View style={{ paddingHorizontal: 16 }} testID="sales-loading">
        <RowSkeleton />
        <RowSkeleton />
        <RowSkeleton />
      </View>
    );
  }
  if (count === 0) {
    return (
      <ScrollView
        refreshControl={
          <RefreshControl
            refreshing={query.isRefetching}
            onRefresh={() => void onRefresh()}
          />
        }
      >
        <EmptyState
          icon={filtered ? "search" : icon}
          title={filtered ? "No matches" : `No ${noun} yet`}
          action={filtered ? undefined : emptyAction}
        />
      </ScrollView>
    );
  }
  return (
    <NativeHost>
      <NativeList onRefresh={onRefresh}>
        {children}
        {query.isError ? (
          <NativeRow
            title={`Couldn’t load more ${noun}`}
            value="Try again"
            onPress={() => void query.fetchNextPage()}
          />
        ) : query.hasNextPage ? (
          <NativeRow
            title={query.isFetchingNextPage ? "Loading" : "Show more"}
            onPress={() => void query.fetchNextPage()}
          />
        ) : null}
      </NativeList>
    </NativeHost>
  );
}

/** The platform's own dialog: one line, a way out and the action. */
export function confirmFirst(
  question: string,
  action: string,
  run: () => void,
  { keep = "Cancel", destructive = false } = {},
): void {
  Alert.alert(question, undefined, [
    { text: keep, style: "cancel" },
    {
      text: action,
      style: destructive ? "destructive" : "default",
      onPress: run,
    },
  ]);
}

/** One command. The key is kept while the outcome is unknown, so trying again
 * records it once; a refusal starts a new attempt. */
export function useSalesCommand<T>({
  prefix,
  run,
  fallback,
  success,
  onDone,
}: {
  prefix: string;
  run: (key: string) => Promise<T>;
  fallback: string;
  /** Confirmed with a toast (ADR-0013). */
  success?: string;
  onDone: (result: T) => unknown;
}): {
  start: () => void;
  pending: boolean;
  error: string | null;
  /** The last try may have been recorded: the form waits on the same one. */
  unknown: boolean;
  clear: () => void;
} {
  const key = useRef<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [unknown, setUnknown] = useState(false);
  const mutation = useMutation({
    meta: success ? { success } : undefined,
    mutationFn: () => run((key.current ??= attemptKey(prefix))),
    onSuccess: (result) => {
      key.current = null;
      setUnknown(false);
      return onDone(result);
    },
    onError: (reason) => {
      const lost = outcomeUnknown(reason);
      if (!lost) key.current = null;
      setUnknown(lost);
      setError(salesRefusal(reason, fallback));
    },
  });
  return {
    start: () => {
      setError(null);
      mutation.mutate();
    },
    pending: mutation.isPending,
    error,
    unknown,
    clear: () => setError(null),
  };
}
