//! Draft invoices — the half-finished work that never reaches the receivables
//! list. Each row reopens the draft in the invoice editor, so an abandoned
//! draft is always reachable. Backed by `commercial/list_headers` with
//! `kind=INVOICE&status=DRAFT`, paged by cursor.

import { useInfiniteQuery, useMutation, useQueryClient } from "@tanstack/react-query";
import * as React from "react";

import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  EmptyState,
  InlineError,
  Skeleton,
} from "@finops/ui/primitives";

import { displayMoney, usePrimaryBook } from "../../lib/finance";
import { Link, navigate } from "../../lib/router";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { listHeaders, suiteKeys, type HeaderRow } from "../suite/api";
import { fmtDate } from "../workbench/helpers";
import { discardInvoiceDraft, receiptError, receiptSucceeded } from "./api";

const PAGE_SIZE = 25;
const DRAFT_PARAMS = { kind: "INVOICE", status: "DRAFT", limit: PAGE_SIZE } as const;

/** Where a draft is reopened. Same route InvoiceNewPage is mounted on. */
export function draftEditPath(headerId: string): string {
  return `/app/money/invoices/${headerId}/edit`;
}

function DraftRow({ row }: { row: HeaderRow }): React.JSX.Element {
  const customer = row.party_name?.trim() || "No customer yet";
  const tenant = useActiveTenant();
  const book = usePrimaryBook();
  const queryClient = useQueryClient();
  const [confirming, setConfirming] = React.useState(false);
  const discard = useMutation({
    mutationFn: async () => {
      const result = await discardInvoiceDraft(
        tenant,
        row.header_id,
        row.row_version,
        book.data ?? null,
      );
      if (!receiptSucceeded(result)) throw new Error(receiptError(result));
    },
    onSuccess: async () => {
      setConfirming(false);
      await queryClient.invalidateQueries({ queryKey: suiteKeys.root() });
    },
  });
  return (
    <li className="flex items-center gap-2 border-b border-border last:border-b-0">
      <Link
        href={draftEditPath(row.header_id)}
        className="flex min-h-11 min-w-0 flex-1 items-center justify-between gap-4 py-2 text-sm text-text hover:bg-surface-2"
      >
        <span className="flex min-w-0 flex-col">
          <span className="truncate font-medium">{customer}</span>
          <span className="truncate text-xs text-text-3">
            {row.temporary_ref} · Created {fmtDate(row.created_at)}
          </span>
        </span>
        <span className="shrink-0 text-right tabular-nums">
          {row.currency} {displayMoney(row.lines_gross_total)}
        </span>
      </Link>
      <Button
        variant="ghost"
        size="compact"
        aria-label={`Discard draft ${row.temporary_ref}`}
        onClick={() => {
          discard.reset();
          setConfirming(true);
        }}
      >
        Discard
      </Button>
      <Dialog open={confirming} onOpenChange={setConfirming}>
        <DialogContent
          title="Discard this draft?"
          description={`${customer}, ${row.temporary_ref}. A draft that was never issued has not touched your books, and discarding it can’t be undone.`}
          size="sm"
          footer={
            <>
              <DialogClose asChild>
                <Button>Keep draft</Button>
              </DialogClose>
              <Button
                variant="destructive-confirm"
                disabled={discard.isPending}
                onClick={() => discard.mutate()}
              >
                {discard.isPending ? "Discarding" : "Discard draft"}
              </Button>
            </>
          }
        >
          {discard.isError ? (
            <InlineError
              message={
                discard.error instanceof Error
                  ? discard.error.message
                  : "The draft could not be discarded."
              }
            />
          ) : null}
        </DialogContent>
      </Dialog>
    </li>
  );
}

export function DraftInvoices(): React.JSX.Element {
  const query = useInfiniteQuery({
    queryKey: [...suiteKeys.headers(DRAFT_PARAMS), "paged"],
    initialPageParam: undefined as string | undefined,
    queryFn: ({ pageParam, signal }) =>
      listHeaders({ ...DRAFT_PARAMS, cursor: pageParam }, { signal }),
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const rows = query.data?.pages.flatMap((page) => page.items) ?? [];

  return (
    <section aria-labelledby="draft-invoices-heading" className="flex flex-col gap-2">
      <h2 id="draft-invoices-heading" className="text-xl font-semibold text-text">
        Drafts
      </h2>
      {query.isPending ? (
        <div role="status" aria-label="Loading drafts" className="flex flex-col gap-2 py-2">
          <Skeleton className="h-11 w-full" />
          <Skeleton className="h-11 w-full" />
        </div>
      ) : query.isError && rows.length === 0 ? (
        <InlineError
          message={`Couldn’t load your drafts. ${queryError(query.error)}`}
          action={
            <Button size="compact" onClick={() => void query.refetch()}>
              Try again
            </Button>
          }
        />
      ) : rows.length === 0 ? (
        <EmptyState
          message="You have no draft invoices. Start one and it will wait here until you issue it."
          action={<Button onClick={() => navigate("/app/money/invoices/new")}>New invoice</Button>}
        />
      ) : (
        <>
          <ul className="flex flex-col border-t border-border">
            {rows.map((row) => (
              <DraftRow key={row.header_id} row={row} />
            ))}
          </ul>
          {query.isError ? (
            <InlineError
              message={`Couldn’t load more drafts. ${queryError(query.error)}`}
              action={
                <Button size="compact" onClick={() => void query.fetchNextPage()}>
                  Try again
                </Button>
              }
            />
          ) : null}
          {query.hasNextPage && !query.isError ? (
            <div>
              <Button
                disabled={query.isFetchingNextPage}
                onClick={() => void query.fetchNextPage()}
              >
                {query.isFetchingNextPage ? "Loading" : "Show more"}
              </Button>
            </div>
          ) : null}
        </>
      )}
    </section>
  );
}
