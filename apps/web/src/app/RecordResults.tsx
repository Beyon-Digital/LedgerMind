//! ⌘K also finds records (`core/search_records`): documents, contacts and
//! accounts, grouped by kind. The server returns only what the person may read.

import { useQuery } from "@tanstack/react-query";
import { formatAmount } from "@finops/api-client";
import type { IconName } from "@finops/icons";
import { Text } from "@finops/ui";
import { Button, EmptyState, InlineError } from "@finops/ui/primitives";

import {
  listWithStatus,
  searchRecords,
  type RecordHit,
  type RecordKind,
} from "../features/lists/api";
import { documentPath } from "../features/money-in/kinds";
import { useDebounced } from "../features/lists/StandardList";
import { stale, workspaceKeys } from "../lib/query";
import { useActiveTenant } from "../lib/ui-hooks";
import { ActionRow } from "./ActionRow";

const GROUPS: Array<{ kind: RecordKind; label: string; icon: IconName }> = [
  { kind: "INVOICE", label: "Invoices", icon: "receipt" },
  { kind: "BILL", label: "Bills", icon: "money-out" },
  { kind: "QUOTE", label: "Quotes", icon: "document" },
  { kind: "CREDIT_NOTE", label: "Credit notes", icon: "document" },
  { kind: "CONTACT", label: "Contacts", icon: "customers" },
  { kind: "ACCOUNT", label: "Accounts", icon: "accounting" },
];

export const MIN_RECORD_QUERY = 2;

/** Where a result opens. A bill's screen is keyed by its payables record, which
 * the search does not carry, so it is looked up first. */
export async function recordHref(hit: RecordHit): Promise<string> {
  const id = encodeURIComponent(hit.id);
  switch (hit.kind) {
    case "INVOICE":
    case "QUOTE":
    case "CREDIT_NOTE":
      return documentPath(hit.kind, id, hit.status === "DRAFT" ? "review" : undefined);
    case "CONTACT":
      return `/app/tools/${hit.subtitle === "Vendor" ? "vendors" : "customers"}/${id}`;
    case "ACCOUNT":
      return `/app/tools/accounting/accounts/${encodeURIComponent(hit.subtitle ?? "")}`;
    case "BILL": {
      const found = await listWithStatus({ kind: "BILL", q: hit.title, limit: 50 }).catch(
        () => null,
      );
      const bill = found?.items.find((row) => row.header_id === hit.id)?.bill_id;
      return bill
        ? `/app/money/bills/${encodeURIComponent(bill)}`
        : `/app/money/bills?q=${encodeURIComponent(hit.title)}`;
    }
  }
}

function describe(hit: RecordHit): string | undefined {
  const amount = hit.amount ? formatAmount(hit.amount, hit.currency) : null;
  return [hit.subtitle, amount].filter(Boolean).join(" · ") || undefined;
}

export function RecordResults({
  query,
  nothingElse,
  onChoose,
}: {
  query: string;
  /** No page or chat matched, so an empty result is the dialog's "No matches". */
  nothingElse: boolean;
  onChoose: (href: string) => void;
}): React.JSX.Element | null {
  const tenant = useActiveTenant();
  const typed = query.trim();
  const q = useDebounced(typed);
  const wanted = q.length >= MIN_RECORD_QUERY && typed.length >= MIN_RECORD_QUERY;
  const records = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "record-search", q],
    staleTime: stale.feed,
    enabled: wanted,
    queryFn: ({ signal }) => searchRecords(q, { signal }),
  });
  const none = <EmptyState message="No matches." className="px-3 py-3" />;
  if (typed.length < MIN_RECORD_QUERY) return typed && nothingElse ? none : null;
  if (!wanted || records.isLoading) return null;
  if (records.isError) {
    return (
      <InlineError
        className="px-3 py-2"
        message="Couldn’t search your records."
        action={
          <Button size="compact" onClick={() => void records.refetch()}>
            Try again
          </Button>
        }
      />
    );
  }
  const hits = records.data ?? [];
  if (hits.length === 0) return nothingElse ? none : null;
  return (
    <>
      {GROUPS.flatMap((group) => {
        const own = hits.filter((hit) => hit.kind === group.kind);
        if (!own.length) return [];
        return [
          <Text key={group.kind} variant="caption" color="tertiary">
            {group.label}
          </Text>,
          ...own.map((hit) => (
            <ActionRow
              key={`${hit.kind}:${hit.id}`}
              label={hit.title}
              description={describe(hit)}
              icon={group.icon}
              onClick={() => void recordHref(hit).then(onChoose)}
            />
          )),
        ];
      })}
    </>
  );
}
