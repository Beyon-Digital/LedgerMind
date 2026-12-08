//! Invoices, bills, quotes and credits as one list: the status a person reads
//! (`commercial/list_with_status`) with totals per status and currency
//! (`commercial/status_totals`). Every figure is the server's own text.

import { useState } from "react";
import { useInfiniteQuery, useQuery } from "@tanstack/react-query";
import { formatAmount, isMoneyString, scaledMoney } from "@finops/api-client";
import type { IconName } from "@finops/icons";

import { currentPath, replace, useSearch } from "../../lib/router";
import { stale } from "../../lib/query";
import { shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { initialsOf } from "../money-in/shared";
import {
  listKeys,
  listWithStatus,
  statusTotals,
  type DisplayStatus,
  type DocumentKindCode,
  type DocumentRow,
  type StatusTotal,
} from "./api";
import {
  ListRow,
  StandardList,
  useDebounced,
  type ListRowProps,
  type RowBadge,
  type SummaryTile,
} from "./StandardList";

const STATUS_ORDER: DisplayStatus[] = [
  "DRAFT",
  "AWAITING_APPROVAL",
  "AWAITING_PAYMENT",
  "OVERDUE",
  "PAID",
  "ISSUED",
  "VOID",
];

export const STATUS_WORDS: Record<DisplayStatus, string> = {
  DRAFT: "Draft",
  AWAITING_APPROVAL: "Awaiting approval",
  AWAITING_PAYMENT: "Awaiting payment",
  OVERDUE: "Overdue",
  PAID: "Paid",
  ISSUED: "Issued",
  VOID: "Void",
};

/** The statuses worth a total at the top: what is still to be done. */
const TILE_ORDER: DisplayStatus[] = [
  "OVERDUE",
  "AWAITING_PAYMENT",
  "AWAITING_APPROVAL",
  "DRAFT",
  "ISSUED",
];

export function statusBadge(status: DisplayStatus): RowBadge {
  return {
    label: STATUS_WORDS[status] ?? status,
    tone: status === "OVERDUE" ? "danger" : status === "PAID" ? "success" : "neutral",
  };
}

export const isOpenStatus = (status: DisplayStatus): boolean =>
  status === "AWAITING_PAYMENT" || status === "OVERDUE";

function differs(a: string, b: string): boolean {
  return isMoneyString(a) && isMoneyString(b) && scaledMoney(a) !== scaledMoney(b);
}

/** What a row shows when its list adds nothing of its own. */
export function documentRow(row: DocumentRow): Omit<ListRowProps, "icon"> {
  const open = isOpenStatus(row.display_status) && row.outstanding_amount != null;
  const total = row.status === "DRAFT" ? row.lines_gross_total : row.gross_total;
  const number = row.document_number ?? row.temporary_ref;
  const when = row.due_date
    ? `Due ${shortDate(row.due_date)}`
    : row.issue_date
      ? shortDate(row.issue_date)
      : `Created ${shortDate(row.created_at)}`;
  const partPaid = open && differs(row.outstanding_amount!, row.gross_total);
  return {
    title: row.party_name?.trim() || number,
    initials: initialsOf(row.party_name),
    meta: row.party_name?.trim() ? `${number} · ${when}` : when,
    amount: formatAmount(open ? row.outstanding_amount : total, row.currency),
    note: partPaid ? `of ${formatAmount(row.gross_total, row.currency)}` : undefined,
    badge: statusBadge(row.display_status),
  };
}

function tilesOf(totals: StatusTotal[]): SummaryTile[] {
  return TILE_ORDER.flatMap((bucket) => {
    const rows = totals.filter((t) => t.bucket === bucket && t.count > 0);
    if (!rows.length) return [];
    return [
      {
        value: bucket,
        label: STATUS_WORDS[bucket],
        count: rows.reduce((sum, row) => sum + row.count, 0),
        totals: rows.map((row) => ({ currency: row.currency, total: row.total })),
      },
    ];
  });
}

/** The status in the address, so a link can open the list already filtered. */
function useStatusParam(): [string, (next: string) => void] {
  const status = new URLSearchParams(useSearch()).get("status") ?? "";
  const set = (next: string) => {
    const query = new URLSearchParams(window.location.search);
    if (next) query.set("status", next);
    else query.delete("status");
    const rest = query.toString();
    replace(`${currentPath()}${rest ? `?${rest}` : ""}`);
  };
  return [status, set];
}

export interface DocumentListProps {
  kind: DocumentKindCode;
  title: string;
  noun: string;
  icon: IconName;
  actions?: React.ReactNode;
  emptyMessage: string;
  emptyAction?: React.ReactNode;
  /** The row as this list shows it, over the shared defaults. */
  row: (row: DocumentRow, base: Omit<ListRowProps, "icon">) => Omit<ListRowProps, "icon">;
}

export function DocumentList({
  kind,
  title,
  noun,
  icon,
  actions,
  emptyMessage,
  emptyAction,
  row,
}: DocumentListProps): React.JSX.Element {
  const tenant = useActiveTenant();
  const [status, setStatus] = useStatusParam();
  const [search, setSearch] = useState(
    () => new URLSearchParams(window.location.search).get("q") ?? "",
  );
  const q = useDebounced(search.trim());
  const totals = useQuery({
    queryKey: [...listKeys.documents(tenant, kind), "totals"],
    staleTime: stale.feed,
    queryFn: ({ signal }) => statusTotals(kind, { signal }),
  });
  const list = useInfiniteQuery({
    queryKey: [...listKeys.documents(tenant, kind), "rows", status, q],
    staleTime: stale.feed,
    initialPageParam: undefined as string | undefined,
    queryFn: ({ pageParam, signal }) =>
      listWithStatus(
        {
          kind,
          bucket: status || undefined,
          q: q || undefined,
          cursor: pageParam,
          limit: 50,
        },
        { signal },
      ),
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const rows = list.data?.pages.flatMap((page) => page.items) ?? [];
  // Tabs follow the data; without the totals every status is offered.
  const present = new Set((totals.data ?? []).filter((t) => t.count > 0).map((t) => t.bucket));
  const tabs = STATUS_ORDER.filter((s) => totals.isError || present.has(s) || s === status).map(
    (value) => ({ value, label: STATUS_WORDS[value] }),
  );

  return (
    <StandardList
      title={title}
      noun={noun}
      actions={actions}
      tiles={tilesOf(totals.data ?? [])}
      tabs={tabs}
      status={status}
      onStatus={setStatus}
      search={search}
      onSearch={setSearch}
      list={list}
      count={rows.length}
      emptyIcon={icon}
      emptyMessage={emptyMessage}
      emptyAction={emptyAction}
    >
      {rows.map((entry) => (
        <ListRow key={entry.header_id} icon={icon} {...row(entry, documentRow(entry))} />
      ))}
    </StandardList>
  );
}
