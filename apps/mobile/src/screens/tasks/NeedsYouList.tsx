//! The list of Needs-you rows with every state designed: a skeleton that matches
//! the rows, an error with a retry, a partial-failure note when a later page
//! could not load, an empty sentence with one action, and the rows. Shared by
//! the Inbox (every row, paged) and Home (the first rows).

import React from "react";
import { View } from "react-native";
import { Button, EmptyState, Notice, RowSkeleton } from "@finops/ui-native";

import type { NeedsYouState } from "../../lib/needs-you-hooks";
import { queryError } from "../../lib/ui-hooks";
import { NeedRow } from "./NeedRow";
import { isUnseen } from "./unseen";

export function NeedsYouList({
  state,
  emptyTitle,
  emptyBody,
  emptyAction,
  compact = false,
  seenThrough,
}: {
  state: NeedsYouState;
  emptyTitle: string;
  emptyBody?: string;
  emptyAction?: React.ReactNode;
  /** Home: what a change does is behind a disclosure on each row. */
  compact?: boolean;
  /** The cursor the person had when they opened the list. `undefined` marks no
   * row new; `null` (never looked) marks every row new. */
  seenThrough?: string | null;
}): React.JSX.Element {
  if (state.failed) {
    return (
      <View style={{ gap: 8 }}>
        <Notice tone="danger">
          {`Couldn’t load what needs you. ${queryError(state.error)}`}
        </Notice>
        <Button variant="secondary" onPress={state.retry}>
          Try again
        </Button>
      </View>
    );
  }
  if (state.loading) {
    return (
      <View accessibilityLabel="Loading what needs you" style={{ gap: 10 }}>
        <RowSkeleton />
        <RowSkeleton />
        <RowSkeleton />
      </View>
    );
  }
  if (state.items.length === 0) {
    return (
      <EmptyState
        icon="tasks"
        title={emptyTitle}
        body={emptyBody}
        action={emptyAction}
      />
    );
  }
  return (
    <View style={{ gap: 10 }}>
      {state.partial ? (
        <View style={{ gap: 8 }}>
          <Notice tone="warning">
            Some rows couldn’t load. The ones that did are shown.
          </Notice>
          <Button variant="secondary" onPress={state.retry}>
            Try again
          </Button>
        </View>
      ) : null}
      {state.items.map((item) => (
        <NeedRow
          key={item.key}
          item={item}
          compact={compact}
          unseen={seenThrough !== undefined && isUnseen(item, seenThrough)}
        />
      ))}
      {state.hasMore && !state.partial ? (
        <Button
          variant="secondary"
          loading={state.loadingMore}
          onPress={state.loadMore}
        >
          Show more
        </Button>
      ) : null}
    </View>
  );
}
