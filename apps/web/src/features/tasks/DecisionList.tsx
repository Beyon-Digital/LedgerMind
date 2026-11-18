//! The list of decisions with every state designed: loading skeleton, inline
//! error with retry, a partial-failure note, an empty sentence with one action,
//! and the rows. Shared by Tasks and Home's "Next decisions".

import { Button, EmptyState, InlineError, Skeleton } from "@finops/ui/primitives";

import { queryError } from "../../lib/ui-hooks";
import { DecisionRow } from "./DecisionRow";
import type { DecisionsState } from "./useDecisions";

export function DecisionList({
  state,
  limit,
  emptyMessage,
  emptyAction,
}: {
  state: DecisionsState;
  /** Show only the first rows (Home). */
  limit?: number;
  emptyMessage: string;
  emptyAction: React.ReactNode;
}): React.JSX.Element {
  if (state.failed) {
    return (
      <InlineError
        message={`Couldn’t load your decisions. ${queryError(state.error)}`}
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
      <div role="status" aria-label="Loading decisions" className="flex flex-col gap-4 py-2">
        <Skeleton className="h-16 w-full" />
        <Skeleton className="h-16 w-full" />
        <Skeleton className="h-16 w-full" />
      </div>
    );
  }
  const rows = limit ? state.decisions.slice(0, limit) : state.decisions;
  return (
    <div className="flex flex-col gap-3">
      {state.partial ? (
        <InlineError
          message="Some decisions couldn’t load. The ones that did are shown."
          action={
            <Button size="compact" onClick={state.retry}>
              Try again
            </Button>
          }
        />
      ) : null}
      {rows.length === 0 ? (
        state.partial ? null : (
          <EmptyState message={emptyMessage} action={emptyAction} />
        )
      ) : (
        <ul className="flex flex-col border-t border-border">
          {rows.map((decision) => (
            <DecisionRow key={decision.key} decision={decision} baseCurrency={state.currency} />
          ))}
        </ul>
      )}
    </div>
  );
}
