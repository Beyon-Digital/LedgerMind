//! The list of Needs-you rows with every state designed: a skeleton that matches
//! the rows, an inline error with a retry, a partial-failure note when a later
//! page could not load, an empty sentence with one action, and the rows. Shared
//! by Tasks (every row, paged) and Home (the first rows).

import { Button, EmptyState, InlineError, Skeleton } from "@finops/ui/primitives";

import type { NeedsYouState } from "../../lib/needs-you-hooks";
import { queryError } from "../../lib/ui-hooks";
import { NeedRow } from "./NeedRow";

export function NeedsYouList({
  state,
  emptyMessage,
  emptyAction,
  compact = false,
}: {
  state: NeedsYouState;
  emptyMessage: string;
  emptyAction?: React.ReactNode;
  /** Home: what a change does is behind a disclosure on each row. */
  compact?: boolean;
}): React.JSX.Element {
  if (state.failed) {
    return (
      <InlineError
        message={`Couldn’t load what needs you. ${queryError(state.error)}`}
        action={
          <Button size="compact" onClick={state.retry}>
            Try again
          </Button>
        }
      />
    );
  }
  if (state.loading) {
    return (
      <div role="status" aria-label="Loading what needs you" className="flex flex-col gap-4 py-2">
        <Skeleton className="h-16 w-full" />
        <Skeleton className="h-16 w-full" />
        <Skeleton className="h-16 w-full" />
      </div>
    );
  }
  if (state.items.length === 0) {
    return <EmptyState icon="success" message={emptyMessage} action={emptyAction} />;
  }
  return (
    <div className="flex flex-col gap-3">
      {state.partial ? (
        <InlineError
          message="Some rows couldn’t load. The ones that did are shown."
          action={
            <Button size="compact" onClick={state.retry}>
              Try again
            </Button>
          }
        />
      ) : null}
      <ul className="flex flex-col border-t border-border">
        {state.items.map((item) => (
          <NeedRow key={item.key} item={item} compact={compact} />
        ))}
      </ul>
      {state.hasMore && !state.partial ? (
        <div>
          <Button size="compact" disabled={state.loadingMore} onClick={state.loadMore}>
            {state.loadingMore ? "Loading" : "Show more"}
          </Button>
        </div>
      ) : null}
    </div>
  );
}
