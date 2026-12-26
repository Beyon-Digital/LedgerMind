//! The list of Needs-you rows with every state designed: a skeleton that matches
//! the rows, an inline error with a retry, a partial-failure note when a later
//! page could not load, an empty sentence with one action, and the rows, paged.
//!
//! Many rows can be approved or rejected together, each through the path its own
//! row names. An accepted suggestion posts a journal the person must see first,
//! so it is approved on its own row only.

import { useState } from "react";
import { createPortal } from "react-dom";
import { useQueryClient } from "@tanstack/react-query";
import { decisionErrorText, formatAmount, relativeWords, type NeedItem } from "@finops/api-client";
import {
  Button,
  EmptyState,
  InlineError,
  PaginationLoadMore,
  Skeleton,
} from "@finops/ui/primitives";

import { dropNeed, type NeedsYouState } from "../../lib/needs-you-hooks";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  BulkBar,
  exportRows,
  ListTable,
  ListTools,
  moneyOrder,
  SortReach,
  useListSelection,
  useListView,
  useSortedRows,
  type BulkAction,
  type ListColumn,
} from "../common/list";
import { useReturnNeeds } from "../gst-returns/tasks";
import { decideNeed, type Verdict } from "./decisions";
import { isSuggestionAccept, NeedRow, refreshDecided } from "./NeedRow";

const needKey = (item: NeedItem) => item.key;
const needName = (item: NeedItem) => [item.title, item.detail].filter(Boolean).join(": ");

function needColumns(onLeaving: (key: string) => void): ListColumn<NeedItem>[] {
  return [
    {
      id: "what",
      label: "What",
      lead: true,
      sortBy: (item) => item.title,
      csv: [
        { label: "What", value: (item) => item.title },
        { label: "Detail", value: (item) => item.detail },
        { label: "Why it waits", value: (item) => item.waiting_reason.words },
      ],
      cell: (item) => <NeedRow item={item} onLeaving={() => onLeaving(item.key)} />,
    },
    {
      id: "who",
      label: "From",
      sortBy: (item) => item.who,
      csv: [{ label: "From", value: (item) => item.who }],
      phone: "lead",
      cell: (item) => item.who,
    },
    {
      id: "asked",
      label: "Asked",
      sortBy: (item) => item.created_at,
      csv: [{ label: "Asked", value: (item) => item.created_at }],
      phone: "lead",
      cell: (item) => (
        <span className="whitespace-nowrap">{relativeWords(item.created_at) ?? "—"}</span>
      ),
    },
    {
      id: "expires",
      label: "Expires",
      sortBy: (item) => item.expires_at,
      csv: [{ label: "Expires", value: (item) => item.expires_at }],
      phone: "lead",
      cell: (item) => {
        const left = relativeWords(item.expires_at);
        if (!left) return "—";
        const past = new Date(item.expires_at!).getTime() < Date.now();
        return <span className="whitespace-nowrap">{past ? `Expired ${left}` : left}</span>;
      },
    },
    {
      id: "amount",
      label: "Amount",
      numeric: true,
      phone: "end",
      sortBy: (item) => moneyOrder(item.amount, item.currency),
      csv: [
        { label: "Amount", value: (item) => item.amount },
        { label: "Currency", value: (item) => item.currency },
      ],
      cell: (item) =>
        item.amount ? (
          <span className="font-medium">{formatAmount(item.amount, item.currency)}</span>
        ) : null,
    },
  ];
}

/** Decide one row and say a refusal the way the row itself would. */
async function decide(item: NeedItem, verdict: Verdict): Promise<void> {
  try {
    await decideNeed(item, verdict);
  } catch (error) {
    // Kept as it is when the server never answered: the run ends there.
    if (error instanceof Error && !("kind" in error)) throw new Error(decisionErrorText(error));
    throw error;
  }
}

const ACTIONS: ReadonlyArray<BulkAction<NeedItem>> = [
  {
    id: "approve",
    label: "Approve",
    done: "approved",
    applies: (item) => item.decide.kind === "inline" && !isSuggestionAccept(item),
    run: (item) => decide(item, "APPROVE"),
  },
  {
    id: "reject",
    label: "Reject",
    done: "rejected",
    danger: true,
    applies: (item) => item.decide.kind === "inline" || item.decide.kind === "reject_only",
    run: (item) => decide(item, "REJECT"),
  },
];

export function NeedsYouList({
  state,
  tools,
  emptyMessage,
  emptyAction,
}: {
  state: NeedsYouState;
  /** Where the page's header takes this list's own actions. */
  tools?: HTMLElement | null;
  emptyMessage: string;
  emptyAction?: React.ReactNode;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const [leaving, setLeaving] = useState<ReadonlySet<string>>(() => new Set());
  const view = useListView<NeedItem>({
    list: "inbox",
    columns: needColumns((key) => setLeaving((now) => new Set([...now, key]))),
  });
  const named = useReturnNeeds(state.items);
  const { rows, loadingAll, partial } = useSortedRows(view, named, {
    hasNextPage: state.hasMore,
    isFetchingNextPage: state.loadingMore,
    isError: state.partial,
    fetchNextPage: state.loadMore,
  });
  const selection = useListSelection(rows.map(needKey));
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
      {tools ? createPortal(<ListTools view={view} rows={rows} file="inbox" />, tools) : null}
      <ListTable
        label="Needs you"
        view={view}
        rows={rows}
        rowId={needKey}
        rowName={needName}
        selection={selection}
        leaving={(item) => leaving.has(item.key)}
        busy={loadingAll}
        tall
      />
      <PaginationLoadMore
        hasMore={state.hasMore && !state.partial}
        pending={state.loadingMore || loadingAll}
        onLoadMore={state.loadMore}
        label="Show more"
      />
      {partial ? <SortReach count={rows.length} /> : null}
      <BulkBar
        rows={rows}
        selection={selection}
        rowId={needKey}
        rowName={needName}
        noun={{ one: "item", many: "items" }}
        actions={ACTIONS}
        onExport={(chosen) => exportRows("inbox", view.visible, chosen)}
        onDone={(done) => {
          for (const item of state.items) {
            if (!done.includes(item.key)) continue;
            // Both verdicts are read as an approval: at worst a read too many.
            refreshDecided(client, tenant, item, "APPROVE");
            dropNeed(client, tenant, item.key);
          }
        }}
      />
    </div>
  );
}
