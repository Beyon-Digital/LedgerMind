//! `/app/firm/inbox`: what waits for the person across every client they can
//! open, newest first. Each row names its workspace. Opening a row switches to
//! that workspace and goes to the record, or to the workspace's own Inbox when
//! the thing is decided there. Nothing is decided from this list: the person
//! first sees the books it belongs to.
//!
//! Expression brief
//! - Context: a firm's person starting the day across many clients.
//! - Personality: steady, exact, quick.
//! - Baseline: low. A dense working list.
//! - Peaks: the client's name beside what waits.
//! - Quiet zones: reasons, dates and amounts. Money never moves.
//! - Levers: weight for the title and the workspace; no accent in the rows.
//! - Guardrails: every Open names its workspace; amounts are exact.

import { useInfiniteQuery, useQueryClient } from "@tanstack/react-query";
import {
  firmApi,
  formatAmount,
  relativeWords,
  type Firm,
  type FirmInboxItem,
  type FirmInboxPage as InboxPage,
} from "@finops/api-client";
import { PageHeader } from "@finops/ui";
import { ArrowUpRight, Building2 } from "@finops/ui/icons";
import {
  Button,
  EmptyState,
  InlineError,
  PaginationLoadMore,
  Skeleton,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@finops/ui/primitives";

import { needItemHref } from "../../app/notifications";
import { useViewport } from "../../app/viewport";
import { selectWorkspace } from "../../lib/active-workspace";
import { workspaceKeys } from "../../lib/query";
import { navigate } from "../../lib/router";
import { recordOpened } from "../../lib/workspace-order";
import { firmKeys, useFirmContext } from "./api";

const TITLE = "Firm inbox";
const PAGE = "mx-auto flex w-full max-w-app flex-col gap-4";
const PAGE_SIZE = 25;

function Loading(): React.JSX.Element {
  return (
    <div role="status" aria-label="Loading the firm inbox" className="flex flex-col gap-2">
      <Skeleton className="h-16 w-full" />
      <Skeleton className="h-16 w-full" />
      <Skeleton className="h-16 w-full" />
    </div>
  );
}

function Workspace({ name }: { name: string }): React.JSX.Element {
  return (
    <span className="inline-flex items-center justify-start gap-2 self-start font-medium text-text">
      <Building2 aria-hidden="true" className="size-4 shrink-0 stroke-icon text-text-3" />
      {name}
    </span>
  );
}

function Row({
  item,
  compact,
  onOpen,
}: {
  item: FirmInboxItem;
  compact: boolean;
  onOpen: () => void;
}): React.JSX.Element {
  const asked = relativeWords(item.created_at);
  const amount = item.amount ? formatAmount(item.amount, item.currency) : null;
  const open = (
    <Button
      size="compact"
      aria-label={`Open ${item.title} in ${item.workspace.name}`}
      onClick={onOpen}
    >
      <ArrowUpRight aria-hidden="true" />
      Open
    </Button>
  );
  return (
    <TableRow>
      <TableCell className="py-3 align-top">
        <div className="flex flex-col gap-1">
          {compact ? <Workspace name={item.workspace.name} /> : null}
          <span className="font-medium">{item.title}</span>
          {item.detail ? <span className="text-text-2">{item.detail}</span> : null}
          <span className="text-text-2">{item.waiting_reason.words}</span>
          {compact ? (
            <>
              <span className="text-xs text-text-3">
                {[item.who, asked].filter(Boolean).join(" · ")}
              </span>
              <div className="flex items-center justify-between gap-3 pt-1">
                <span className="whitespace-nowrap font-medium tabular-nums">{amount}</span>
                {open}
              </div>
            </>
          ) : null}
        </div>
      </TableCell>
      {compact ? null : (
        <>
          <TableCell className="py-3 align-top">
            <Workspace name={item.workspace.name} />
          </TableCell>
          <TableCell className="py-3 align-top">{item.who}</TableCell>
          <TableCell className="whitespace-nowrap py-3 align-top text-text-2">{asked}</TableCell>
          <TableCell numeric className="py-3 align-top">
            {amount}
          </TableCell>
          <TableCell className="py-2 text-right align-top">{open}</TableCell>
        </>
      )}
    </TableRow>
  );
}

function Inbox({ firm }: { firm: Firm }): React.JSX.Element {
  const queryClient = useQueryClient();
  const { compact } = useViewport();
  const inbox = useInfiniteQuery({
    queryKey: firmKeys.inbox(firm.id),
    // Someone may have decided a row since: it is read again on every visit.
    staleTime: 0,
    initialPageParam: null as string | null,
    queryFn: ({ pageParam, signal }) =>
      firmApi.inbox(firm.id, { limit: PAGE_SIZE, cursor: pageParam }, { signal }),
    getNextPageParam: (page: InboxPage) => page.next_cursor,
  });
  const items = inbox.data?.pages.flatMap((page) => page.items) ?? [];
  const count = inbox.data?.pages[0]?.count ?? 0;

  const open = (item: FirmInboxItem) => {
    const { tenant_id: tenant } = item.workspace;
    recordOpened(tenant);
    selectWorkspace(tenant);
    // The membership may be newer than the list the switcher last read.
    void queryClient.invalidateQueries({ queryKey: workspaceKeys.tenants() });
    navigate(needItemHref(item));
  };

  return (
    <div className={PAGE}>
      <PageHeader title={TITLE} subtitle={count > 0 ? `${count} waiting` : undefined} />
      {inbox.isPending ? (
        <Loading />
      ) : inbox.isError && items.length === 0 ? (
        <InlineError
          message="We couldn’t load the firm inbox."
          action={
            <Button size="compact" onClick={() => void inbox.refetch()}>
              Try again
            </Button>
          }
        />
      ) : items.length === 0 ? (
        <EmptyState icon="inbox" message="Nothing waiting in any client." />
      ) : (
        <>
          <Table aria-label={TITLE}>
            <TableHeader>
              <TableRow>
                <TableHead>What</TableHead>
                {compact ? null : (
                  <>
                    <TableHead>Client</TableHead>
                    <TableHead>From</TableHead>
                    <TableHead>Asked</TableHead>
                    <TableHead numeric>Amount</TableHead>
                    <TableHead>
                      <span className="sr-only">Open</span>
                    </TableHead>
                  </>
                )}
              </TableRow>
            </TableHeader>
            <TableBody>
              {items.map((item) => (
                // A key is unique in its own workspace only.
                <Row
                  key={`${item.workspace.tenant_id}/${item.key}`}
                  item={item}
                  compact={compact}
                  onOpen={() => open(item)}
                />
              ))}
            </TableBody>
          </Table>
          {inbox.isFetchNextPageError ? <InlineError message="We couldn’t load more." /> : null}
          <PaginationLoadMore
            hasMore={inbox.hasNextPage}
            pending={inbox.isFetchingNextPage}
            onLoadMore={() => void inbox.fetchNextPage()}
            label="Show more"
          />
        </>
      )}
    </div>
  );
}

export function FirmInboxPage(): React.JSX.Element {
  const { query, firm } = useFirmContext();
  if (firm) return <Inbox key={firm.id} firm={firm} />;
  return (
    <div className={PAGE}>
      <PageHeader title={TITLE} />
      {query.isPending ? (
        <Loading />
      ) : query.isError ? (
        <InlineError
          message="We couldn’t load your firm."
          action={
            <Button size="compact" onClick={() => void query.refetch()}>
              Try again
            </Button>
          }
        />
      ) : (
        <EmptyState
          icon="group"
          message="You are not in a firm yet."
          action={
            <Button variant="secondary" onClick={() => navigate("/app/firm")}>
              Clients
            </Button>
          }
        />
      )}
    </div>
  );
}
