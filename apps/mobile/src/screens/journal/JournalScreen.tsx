import React from "react";
import { useRouter } from "expo-router";
import { useInfiniteQuery } from "@tanstack/react-query";
import { Button, DataCard, ListRow } from "@finops/ui-native";

import { usePrimaryBook } from "../../lib/finance";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  fmtDate,
  listJournals,
  shortId,
  type JournalEntryRow,
} from "../../lib/workbench";
import { ScreenShell } from "../../components/shell";

/** `screen.journal` — the journal explorer: committed journals for the
 * primary book, keyset-paged (head_seq ASC wire → shown as pages), rows
 * open the detail surface with lines + command provenance. */
export function JournalScreen(): React.JSX.Element {
  const router = useRouter();
  const tenant = useActiveTenant();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const journals = useInfiniteQuery({
    queryKey: [...workspaceKeys.ledger(tenant), "journals", bookId],
    staleTime: stale.overview,
    enabled: bookId != null,
    initialPageParam: undefined as string | undefined,
    queryFn: ({ pageParam, signal }) =>
      listJournals(bookId ?? undefined, pageParam, 50, { signal }),
    getNextPageParam: (page) => page.next_cursor ?? undefined,
  });
  const rows: JournalEntryRow[] = (journals.data?.pages ?? []).flatMap(
    (p) => p.items ?? [],
  );

  return (
    <ScreenShell route="/accounting/accounts" title="Journal">
      <DataCard
        icon="accounting"
        title="Journal entries"
        subtitle="Every posted entry, newest first — open one for lines and command provenance."
        loading={book.isLoading || journals.isLoading}
        error={
          journals.error
            ? { message: queryError(journals.error) }
            : bookId == null && !book.isLoading
              ? { message: "No primary book provisioned for this entity." }
              : null
        }
        onRetry={() => void journals.refetch()}
        empty={{
          title: "No entries yet",
          body: "Journals appear here once entries post to this book.",
        }}
        footer={
          journals.hasNextPage ? (
            <Button
              variant="secondary"
              size="sm"
              loading={journals.isFetchingNextPage}
              onPress={() => void journals.fetchNextPage()}
            >
              Load more
            </Button>
          ) : undefined
        }
      >
        {rows.map((j) => (
          <ListRow
            key={j.id}
            icon={j.reversal_of ? "refresh" : "accounting"}
            title={j.description || `Journal ${j.head_seq}`}
            subtitle={`${fmtDate(j.accounting_date)} · seq ${j.head_seq} · ${shortId(j.command_id)}`}
            trailingBottom={
              <Button
                variant="ghost"
                size="sm"
                onPress={() => router.push(`/journal/${j.id}` as never)}
              >
                Open
              </Button>
            }
            onPress={() => router.push(`/journal/${j.id}` as never)}
          />
        ))}
      </DataCard>
    </ScreenShell>
  );
}
