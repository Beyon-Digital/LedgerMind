//! Reads behind Needs you (AI-first surface, requirements 2.1 to 2.10, 9.3):
//! Home's first rows and Tasks' pages come from the same server read, which
//! already decides who may see what and how each row can be decided. Both land
//! under one tenant-scoped key, so one invalidation after a decision refreshes
//! both. Mirrors the web hooks.

import {
  useInfiniteQuery,
  useQuery,
  type InfiniteData,
  type QueryClient,
} from "@tanstack/react-query";
import {
  financeV2Api,
  type NeedItem,
  type NeedsYouPage,
} from "@finops/api-client";

import { stale, workspaceKeys } from "./query";
import { useActiveTenant } from "./ui-hooks";

/** How many rows Home shows before "See all". */
export const HOME_NEEDS = 5;
/** Tasks pages through the whole list at this size. */
const PAGE = 25;

export interface NeedsYouState {
  items: NeedItem[];
  /** Everything that waits for the person, not only what is loaded. */
  count: number;
  /** Nothing has arrived yet. */
  loading: boolean;
  /** The list could not be read at all. */
  failed: boolean;
  /** Some rows are shown but a later page could not be read. */
  partial: boolean;
  error: unknown;
  retry: () => void;
  hasMore: boolean;
  loadMore: () => void;
  loadingMore: boolean;
}

/** The first rows and the count, for Home. */
export function useNeedsYouPreview(): NeedsYouState {
  const tenant = useActiveTenant();
  const query = useQuery({
    queryKey: workspaceKeys.needsYouHome(tenant),
    staleTime: stale.feed,
    queryFn: ({ signal }) =>
      financeV2Api.reads.needsYou({ limit: HOME_NEEDS }, { signal }),
  });
  return {
    items: query.data?.items ?? [],
    count: query.data?.count ?? 0,
    loading: query.isLoading,
    failed: query.isError,
    partial: false,
    error: query.error,
    retry: () => void query.refetch(),
    hasMore: false,
    loadMore: () => undefined,
    loadingMore: false,
  };
}

/** Every row, a page at a time, for Tasks. */
export function useNeedsYouPages(): NeedsYouState {
  const tenant = useActiveTenant();
  const query = useInfiniteQuery({
    queryKey: workspaceKeys.needsYouPages(tenant),
    staleTime: stale.feed,
    initialPageParam: undefined as string | undefined,
    queryFn: ({ signal, pageParam }) =>
      financeV2Api.reads.needsYou(
        { limit: PAGE, cursor: pageParam },
        { signal },
      ),
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const pages = query.data?.pages ?? [];
  const items = pages.flatMap((page) => page.items);
  const shown = items.length > 0;
  return {
    items,
    count: pages.at(-1)?.count ?? 0,
    loading: query.isLoading,
    failed: query.isError && !shown,
    partial: query.isError && shown,
    error: query.error,
    retry: () =>
      void (query.isFetchNextPageError
        ? query.fetchNextPage()
        : query.refetch()),
    hasMore: query.hasNextPage,
    loadMore: () => void query.fetchNextPage(),
    loadingMore: query.isFetchingNextPage,
  };
}

/** Take a decided row out of every cached list and count, then ask the server
 * for the truth. Home's count and Tasks' pages never show a row that was just
 * decided, and the tab badge and the other lists refresh. */
export function dropNeed(
  client: QueryClient,
  tenant: string,
  key: string,
): void {
  client.setQueryData<NeedsYouPage>(
    workspaceKeys.needsYouHome(tenant),
    (old) => {
      if (!old || !old.items.some((item) => item.key === key)) return old;
      return {
        ...old,
        items: old.items.filter((item) => item.key !== key),
        count: Math.max(0, old.count - 1),
      };
    },
  );
  client.setQueryData<InfiniteData<NeedsYouPage, string | undefined>>(
    workspaceKeys.needsYouPages(tenant),
    (old) => {
      if (
        !old ||
        !old.pages.some((page) => page.items.some((item) => item.key === key))
      ) {
        return old;
      }
      // Every page carries the whole list's count, and the last one is read.
      return {
        ...old,
        pages: old.pages.map((page) => ({
          ...page,
          items: page.items.filter((item) => item.key !== key),
          count: Math.max(0, page.count - 1),
        })),
      };
    },
  );
  void client.invalidateQueries({ queryKey: workspaceKeys.needsYou(tenant) });
  void client.invalidateQueries({ queryKey: workspaceKeys.inboxState(tenant) });
  // A decided approval no longer lapses, so Coming up drops it too.
  void client.invalidateQueries({ queryKey: workspaceKeys.comingUp(tenant) });
}
