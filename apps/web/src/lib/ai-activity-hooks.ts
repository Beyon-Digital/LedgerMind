//! The read behind the AI activity log (AI-first surface, requirements 6.1 to
//! 6.6): what Copilot tried to change in this workspace, newest first, filtered
//! by outcome, channel and day range, and paged by the server's cursor. A page
//! can be short while a cursor is present (a filter that matches rarely scans a
//! stretch of history per call), so the log follows the cursor until it ends.

import { useCallback } from "react";
import { useInfiniteQuery } from "@tanstack/react-query";
import {
  financeV2Api,
  type AiActivityChannel,
  type AiActivityEntry,
  type AiActivityOutcome,
} from "@finops/api-client";

import { stale, workspaceKeys } from "./query";
import { useActiveTenant } from "./ui-hooks";

/** The filters of the log; an absent one means "any". Days are `YYYY-MM-DD`. */
export interface ActivityFilters {
  outcome?: AiActivityOutcome;
  channel?: AiActivityChannel;
  from?: string;
  to?: string;
}

const PAGE = 25;

export interface AiActivityState {
  entries: AiActivityEntry[];
  /** How many pages have been read. */
  pages: number;
  loading: boolean;
  /** Nothing could be read at all. */
  failed: boolean;
  /** Some entries are shown but a later page could not be read. */
  partial: boolean;
  error: unknown;
  retry: () => void;
  hasMore: boolean;
  loadMore: () => void;
  loadingMore: boolean;
}

/** `enabled` is false while the filters cannot be sent (a start day after the end
 * day); the state then reads as empty and idle. */
export function useAiActivity(filters: ActivityFilters, enabled = true): AiActivityState {
  const tenant = useActiveTenant();
  const query = useInfiniteQuery({
    queryKey: [...workspaceKeys.aiActivity(tenant), "list", filters] as const,
    enabled,
    staleTime: stale.feed,
    initialPageParam: undefined as string | undefined,
    queryFn: ({ signal, pageParam }) =>
      financeV2Api.reads.aiActivity({ ...filters, limit: PAGE, cursor: pageParam }, { signal }),
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const { fetchNextPage } = query;
  const loadMore = useCallback(() => void fetchNextPage(), [fetchNextPage]);
  const entries = query.data?.pages.flatMap((page) => page.items) ?? [];
  const shown = entries.length > 0;
  return {
    entries,
    pages: query.data?.pages.length ?? 0,
    loading: enabled && query.isLoading,
    failed: query.isError && !shown,
    partial: query.isError && shown,
    error: query.error,
    retry: () => void (query.isFetchNextPageError ? query.fetchNextPage() : query.refetch()),
    hasMore: query.hasNextPage,
    loadMore,
    loadingMore: query.isFetchingNextPage,
  };
}
