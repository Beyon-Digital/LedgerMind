//! Every document raised for one customer or vendor, newest first, from
//! `reads/commercial/list_headers?party_id=` (which also covers records merged
//! into this one).

import { useInfiniteQuery } from "@tanstack/react-query";
import { Badge, Button, EmptyState, InlineError, Skeleton } from "@finops/ui/primitives";

import { stale } from "../../lib/query";
import { Link } from "../../lib/router";
import { queryError } from "../../lib/ui-hooks";
import { listHeaders, suiteKeys, type HeaderRow } from "../suite/api";
import { fmtDate, titleCase } from "../workbench/Workbench";
import { formatAmount } from "@finops/api-client";

const PAGE_SIZE = 25;

function invoiceHref(row: HeaderRow): string | null {
  if (row.document_kind !== "INVOICE") return null;
  const base = `/app/money/invoices/${encodeURIComponent(row.header_id)}`;
  return row.status === "DRAFT" ? `${base}/edit` : base;
}

function TransactionRow({ row }: { row: HeaderRow }): React.JSX.Element {
  const href = invoiceHref(row);
  const name = `${titleCase(row.document_kind)} ${row.document_number ?? row.temporary_ref}`;
  return (
    <li className="flex min-h-11 flex-wrap items-center gap-3 border-b border-border py-3 last:border-b-0">
      <span className="flex min-w-0 grow basis-1/2 flex-col">
        {href ? (
          <Link href={href} className="truncate text-sm font-medium text-accent hover:underline">
            {name}
          </Link>
        ) : (
          <span className="truncate text-sm font-medium text-text">{name}</span>
        )}
        <span className="text-xs text-text-3">
          {fmtDate(row.issue_date ?? row.created_at)}
          {row.due_date ? ` · Due ${fmtDate(row.due_date)}` : ""}
        </span>
      </span>
      <Badge>{titleCase(row.status)}</Badge>
      <span className="text-right text-sm whitespace-nowrap tabular-nums text-text">
        {/* A draft has no header total until it is issued. */}
        {formatAmount(
          row.status === "DRAFT" ? row.lines_gross_total : row.gross_total,
          row.currency,
        )}
      </span>
    </li>
  );
}

export function PartyTransactions({ partyId }: { partyId: string }): React.JSX.Element {
  const params = { party_id: partyId, limit: PAGE_SIZE };
  const query = useInfiniteQuery({
    queryKey: [...suiteKeys.headers(params), "paged"],
    staleTime: stale.feed,
    initialPageParam: undefined as string | undefined,
    queryFn: ({ pageParam, signal }) => listHeaders({ ...params, cursor: pageParam }, { signal }),
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const rows = query.data?.pages.flatMap((page) => page.items) ?? [];

  if (query.isPending)
    return (
      <div role="status" aria-label="Loading transactions" className="flex flex-col gap-2">
        <Skeleton className="h-11 w-full" />
        <Skeleton className="h-11 w-full" />
      </div>
    );
  return (
    <>
      {query.isError ? (
        <InlineError
          message={queryError(query.error)}
          action={
            <Button
              size="compact"
              onClick={() => void (rows.length ? query.fetchNextPage() : query.refetch())}
            >
              Try again
            </Button>
          }
        />
      ) : null}
      {rows.length === 0 && !query.isError ? (
        <EmptyState icon="document" message="No transactions yet." />
      ) : (
        <ul aria-label="Transactions" className="m-0 flex list-none flex-col p-0">
          {rows.map((row) => (
            <TransactionRow key={row.header_id} row={row} />
          ))}
        </ul>
      )}
      {query.hasNextPage && !query.isError ? (
        <div>
          <Button disabled={query.isFetchingNextPage} onClick={() => void query.fetchNextPage()}>
            {query.isFetchingNextPage ? "Loading" : "Show more"}
          </Button>
        </div>
      ) : null}
    </>
  );
}
