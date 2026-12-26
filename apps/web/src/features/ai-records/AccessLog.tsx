//! Who opened, exported or reported AI requests, and when old ones were
//! deleted. For the owner and external auditors; the server refuses others.

import { useInfiniteQuery } from "@tanstack/react-query";
import { aiRecords, type AiRecordAction, type AiRecordEvent } from "@finops/api-client";
import {
  Button,
  EmptyState,
  InlineError,
  PaginationLoadMore,
  Skeleton,
} from "@finops/ui/primitives";

import { formatDate } from "../../lib/dates";
import { useMembers } from "../../lib/done-for-you-hooks";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import type { Member } from "../suite/api";

const WORDS: Record<AiRecordAction, string> = {
  viewed: "opened a request",
  exported: "exported requests",
  reported: "reported an answer",
  retention_changed: "changed how long requests are kept",
  purged: "deleted requests past their time",
  operator_opened: "opened a reported request",
};

function actor(event: AiRecordEvent, members: readonly Member[]): string {
  if (event.actor_kind === "operator") return "A LedgerMind operator";
  if (event.actor_kind === "system" || !event.actor_id) return "LedgerMind";
  const member = members.find((candidate) => candidate.user_id === event.actor_id);
  return member?.is_you ? "You" : (member?.label ?? "Someone no longer here");
}

/** The number of records an event was about, when it says. */
function count(event: AiRecordEvent): string | null {
  const { detail } = event;
  if (detail === null || typeof detail !== "object" || Array.isArray(detail)) return null;
  const records = detail.records;
  return typeof records === "number"
    ? `${records} ${records === 1 ? "request" : "requests"}`
    : null;
}

export function AccessLog(): React.JSX.Element {
  const tenant = useActiveTenant();
  const members = useMembers();
  const query = useInfiniteQuery({
    queryKey: [...workspaceKeys.aiRecords(tenant), "events"],
    staleTime: stale.feed,
    initialPageParam: undefined as string | undefined,
    queryFn: ({ pageParam, signal }) =>
      aiRecords.events({ limit: 50, cursor: pageParam }, { signal }),
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const events = query.data?.pages.flatMap((page) => page.items) ?? [];
  if (query.isPending)
    return (
      <div role="status" aria-label="Loading the access log" className="flex flex-col gap-2">
        <Skeleton className="h-12 w-full" />
        <Skeleton className="h-12 w-full" />
      </div>
    );
  if (query.isError && events.length === 0)
    return (
      <InlineError
        message={`Couldn’t load the access log. ${queryError(query.error)}`}
        action={
          <Button size="compact" onClick={() => void query.refetch()}>
            Try again
          </Button>
        }
      />
    );
  if (events.length === 0) return <EmptyState icon="audit" message="Nobody has opened any yet." />;
  return (
    <>
      <ul
        aria-label="Access log"
        className="m-0 flex list-none flex-col divide-y divide-border border-y border-border p-0"
      >
        {events.map((event) => (
          <li key={event.id} className="flex flex-col gap-1 py-3">
            <span className="text-base text-text">
              <span className="font-medium">{actor(event, members.data ?? [])}</span>{" "}
              {WORDS[event.action] ?? event.action.replace(/_/g, " ")}
            </span>
            <span className="text-sm tabular-nums text-text-2">
              {[
                formatDate(event.at, { dateStyle: "medium", timeStyle: "short" }) ?? event.at,
                count(event),
              ]
                .filter(Boolean)
                .join(" · ")}
            </span>
          </li>
        ))}
      </ul>
      {query.isError ? (
        <InlineError message={`Couldn’t load more. ${queryError(query.error)}`} />
      ) : null}
      <PaginationLoadMore
        hasMore={query.hasNextPage}
        pending={query.isFetchingNextPage}
        onLoadMore={() => void query.fetchNextPage()}
        label="Show more"
      />
    </>
  );
}
