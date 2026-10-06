//! `screen.journal` (expert-workbench) — the committed-journal explorer:
//! `core/journals` keyset stream (chronological by head_seq — the ledger's
//! own ordering) in a dense table; rows open the journal detail with its
//! posted lines and command provenance.

import { useState } from "react";
import { useInfiniteQuery } from "@tanstack/react-query";

import { Badge, Button } from "@finops/ui";
import { navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  BookScopeSelect,
  TableCard,
  Workbench,
  fmtDate,
  shortId,
  useBookScope,
} from "../workbench/Workbench";
import { listJournals, type JournalEntryRow } from "../../lib/workbench";

export function JournalPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const scope = useBookScope();
  const bookId = scope.bookId;
  const [search, setSearch] = useState("");
  const journals = useInfiniteQuery({
    queryKey: [...workspaceKeys.ledger(tenant), "journals", bookId ?? "none"],
    staleTime: stale.accounts,
    enabled: bookId != null,
    queryFn: ({ pageParam, signal }) =>
      listJournals(bookId as string, pageParam ?? undefined, 50, { signal }),
    initialPageParam: null as string | null,
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const rows = (journals.data?.pages.flatMap((p) => p.items) ?? []).filter(
    (j) =>
      !search.trim() ||
      `${j.description} ${j.id} ${j.head_seq}`.toLowerCase().includes(search.trim().toLowerCase()),
  );
  return (
    <Workbench
      title="Journal"
      subtitle="Committed postings and their lines."
      scope={<BookScopeSelect scope={scope} />}
      actions={
        <Button variant="secondary" onClick={() => navigate("/app/tools/accounting")}>
          Chart of accounts
        </Button>
      }
    >
      <TableCard<JournalEntryRow>
        title="Committed journals"
        subtitle="Head sequence order — the ledger's own chronology."
        columns={[
          { label: "Seq", width: "70px", align: "right", render: (j) => `#${j.head_seq}` },
          { label: "Date", width: "110px", render: (j) => fmtDate(j.accounting_date) },
          { label: "Description", width: "2fr", render: (j) => j.description || "—" },
          {
            label: "Reversal",
            width: "80px",
            render: (j) => (j.reversal_of ? <Badge tone="warning">Reversal</Badge> : ""),
          },
          { label: "Journal", width: "90px", render: (j) => shortId(j.id) },
          { label: "Command", width: "90px", render: (j) => shortId(j.command_id) },
        ]}
        rows={rows}
        getKey={(j) => j.id}
        onRowClick={(j) => navigate(`/app/tools/journal/${j.id}`)}
        filter={{
          search,
          onSearchChange: setSearch,
          searchPlaceholder: "Search journals…",
          extra: <BookScopeSelect scope={scope} />,
        }}
        loading={scope.loading || journals.isLoading}
        error={scope.error || journals.error ? (scope.error ?? queryError(journals.error)) : null}
        onRetry={() => void journals.refetch()}
        emptyTitle="No journals yet"
        emptyBody="Post your first journal entry from the accounting workbench."
        footer={
          journals.hasNextPage ? (
            <Button
              variant="ghost"
              size="sm"
              onClick={() => void journals.fetchNextPage()}
              loading={journals.isFetchingNextPage}
            >
              Load more journals
            </Button>
          ) : undefined
        }
      />
    </Workbench>
  );
}
