//! Invoices, bills, quotes and credits as one list: the status a person reads
//! (`commercial/list_with_status`) with totals per status and currency
//! (`commercial/status_totals`). Every figure is the server's own text.

import { useMemo, useState } from "react";
import { useInfiniteQuery, useQuery } from "@tanstack/react-query";
import { formatAmount, isMoneyString, scaledMoney } from "@finops/api-client";
import type { IconName } from "@finops/icons";
import { Badge, IconChip } from "@finops/ui/primitives";

import { currentPath, Link, replace, useSearch } from "../../lib/router";
import { stale } from "../../lib/query";
import { shortDate, useActiveTenant } from "../../lib/ui-hooks";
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
  type Noun,
} from "../common/list";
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
import { useRefreshDocuments } from "./documentActions";
import { StandardList, useDebounced, type RowBadge, type SummaryTile } from "./StandardList";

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

const NOUNS: Record<DocumentKindCode, Noun> = {
  INVOICE: { one: "invoice", many: "invoices" },
  BILL: { one: "bill", many: "bills" },
  QUOTE: { one: "quote", many: "quotes" },
  CREDIT_NOTE: { one: "credit note", many: "credit notes" },
  DEBIT_NOTE: { one: "vendor credit", many: "vendor credits" },
};
const isPurchase = (kind: DocumentKindCode) => kind === "BILL" || kind === "DEBIT_NOTE";

/** What a list can say about its rows that the shared read does not. */
export interface DocumentCells {
  /** The document's number; a bill shows the vendor's own. */
  number: string;
  badge: RowBadge;
  href?: string;
  /** The one thing to do from the list. */
  action?: React.ReactNode;
}

function documentCells(row: DocumentRow): DocumentCells {
  return {
    number: row.document_number ?? row.temporary_ref,
    badge: statusBadge(row.display_status),
  };
}

/** What is still owed while a document is open, else its total. A draft has no
 * total of its own yet: its lines' sum is the server's too. */
const totalOf = (row: DocumentRow): string =>
  row.status === "DRAFT" ? row.lines_gross_total : row.gross_total;
function amountOf(row: DocumentRow): { amount: string; of: string | null } {
  const open = isOpenStatus(row.display_status) && row.outstanding_amount != null;
  if (!open) return { amount: totalOf(row), of: null };
  const amount = row.outstanding_amount!;
  return { amount, of: differs(amount, row.gross_total) ? row.gross_total : null };
}

function documentColumns(
  kind: DocumentKindCode,
  icon: IconName,
  cells: (row: DocumentRow) => DocumentCells,
): ListColumn<DocumentRow>[] {
  // A quote or a credit has no day it falls due that anyone waits for.
  const falls = kind === "INVOICE" || kind === "BILL";
  const contact = isPurchase(kind) ? "Vendor" : "Customer";
  return [
    {
      id: "contact",
      label: contact,
      lead: true,
      sortBy: (row) => row.party_name?.trim() || null,
      csv: [{ label: contact, value: (row) => row.party_name?.trim() }],
      cell: (row) => {
        const name = row.party_name?.trim() || `No ${contact.toLowerCase()}`;
        const { href } = cells(row);
        return (
          <span className="flex min-w-0 items-center gap-3">
            {/* A phone gives the name the width a picture would take. */}
            <IconChip
              icon={icon}
              initials={initialsOf(row.party_name)}
              size="sm"
              className="hidden md:inline-flex"
            />
            {href ? (
              <Link href={href} className="min-w-0">
                {/* On its own element: the legacy link rule sets the link's
                    own colour and would win. */}
                <span className="text-base font-medium text-text">{name}</span>
              </Link>
            ) : (
              <span className="min-w-0 text-base font-medium">{name}</span>
            )}
          </span>
        );
      },
    },
    {
      id: "number",
      label: "Number",
      sortBy: (row) => cells(row).number,
      csv: [{ label: "Number", value: (row) => cells(row).number }],
      cell: (row) => <span className="whitespace-nowrap">{cells(row).number}</span>,
    },
    {
      id: "issued",
      label: "Date",
      defaultHidden: falls,
      sortBy: (row) => row.issue_date,
      csv: [{ label: "Date", value: (row) => row.issue_date }],
      cell: (row, place) =>
        row.issue_date ? (
          <span className="whitespace-nowrap">{shortDate(row.issue_date)}</span>
        ) : place === "under" ? null : (
          "—"
        ),
    },
    {
      id: "due",
      label: "Due",
      defaultHidden: !falls,
      sortBy: (row) => row.due_date,
      csv: [{ label: "Due", value: (row) => row.due_date }],
      cell: (row, place) =>
        place === "under" ? (
          row.due_date ? (
            <span className="whitespace-nowrap">{`Due ${shortDate(row.due_date)}`}</span>
          ) : null
        ) : row.due_date ? (
          <span className="whitespace-nowrap">{shortDate(row.due_date)}</span>
        ) : (
          "—"
        ),
    },
    {
      id: "created",
      label: "Created",
      defaultHidden: true,
      sortBy: (row) => row.created_at,
      csv: [{ label: "Created", value: (row) => row.created_at.slice(0, 10) }],
      cell: (row, place) => (
        <span className="whitespace-nowrap">
          {`${place === "under" ? "Created " : ""}${shortDate(row.created_at)}`}
        </span>
      ),
    },
    {
      id: "status",
      label: "Status",
      sortBy: (row) => STATUS_ORDER.indexOf(row.display_status),
      csv: [{ label: "Status", value: (row) => cells(row).badge.label }],
      cell: (row) => {
        const { badge } = cells(row);
        return <Badge tone={badge.tone}>{badge.label}</Badge>;
      },
    },
    {
      id: "total",
      label: "Total",
      numeric: true,
      defaultHidden: true,
      sortBy: (row) => moneyOrder(totalOf(row), row.currency),
      csv: [
        { label: "Total", value: totalOf },
        { label: "Total currency", value: (row) => row.currency },
      ],
      cell: (row, place) =>
        `${place === "under" ? "Total " : ""}${formatAmount(totalOf(row), row.currency)}`,
    },
    {
      id: "amount",
      label: falls ? "Amount due" : "Amount",
      numeric: true,
      phone: "end",
      sortBy: (row) => moneyOrder(amountOf(row).amount, row.currency),
      csv: [
        { label: falls ? "Amount due" : "Amount", value: (row) => amountOf(row).amount },
        { label: "Currency", value: (row) => row.currency },
      ],
      cell: (row) => {
        const { amount, of } = amountOf(row);
        return (
          <>
            <span className="block font-medium">{formatAmount(amount, row.currency)}</span>
            {of ? (
              <span className="block text-xs text-text-3">{`of ${formatAmount(of, row.currency)}`}</span>
            ) : null}
          </>
        );
      },
    },
    {
      id: "actions",
      label: "Actions",
      controls: true,
      cell: (row) => {
        const { action } = cells(row);
        return action ? <span className="flex justify-end">{action}</span> : null;
      },
    },
  ];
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
  icon: IconName;
  actions?: React.ReactNode;
  emptyMessage: string;
  emptyAction?: React.ReactNode;
  /** The row as this list shows it, over the shared defaults. */
  row: (row: DocumentRow, base: DocumentCells) => DocumentCells;
  /** What can be done with the rows a person chose. */
  bulk?: ReadonlyArray<BulkAction<DocumentRow>>;
}

export function DocumentList({
  kind,
  title,
  icon,
  actions,
  emptyMessage,
  emptyAction,
  row,
  bulk,
}: DocumentListProps): React.JSX.Element {
  const tenant = useActiveTenant();
  const noun = NOUNS[kind];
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
  const loaded = useMemo(() => list.data?.pages.flatMap((page) => page.items) ?? [], [list.data]);
  const cells = (entry: DocumentRow) => row(entry, documentCells(entry));
  const view = useListView<DocumentRow>({
    list: noun.many,
    columns: documentColumns(kind, icon, cells),
    filters: { status, search },
    onFilters: (filters) => {
      setStatus(filters.status ?? "");
      setSearch(filters.search ?? "");
    },
  });
  const { rows, loadingAll, partial } = useSortedRows(view, loaded, list);
  const rowId = (entry: DocumentRow) => entry.header_id;
  const rowName = (entry: DocumentRow) =>
    [entry.party_name?.trim(), cells(entry).number].filter(Boolean).join(" ");
  const selection = useListSelection(rows.map(rowId));
  const refresh = useRefreshDocuments();
  const file = noun.many.replace(/ /g, "-");
  // Tabs follow the data; without the totals every status is offered.
  const present = new Set((totals.data ?? []).filter((t) => t.count > 0).map((t) => t.bucket));
  const tabs = STATUS_ORDER.filter((s) => totals.isError || present.has(s) || s === status).map(
    (value) => ({ value, label: STATUS_WORDS[value] }),
  );

  return (
    <StandardList
      title={title}
      noun={noun.many}
      actions={
        <>
          <ListTools view={view} rows={rows} file={file} />
          {actions}
        </>
      }
      tiles={tilesOf(totals.data ?? [])}
      tabs={tabs}
      status={status}
      onStatus={setStatus}
      search={search}
      onSearch={setSearch}
      list={list}
      count={rows.length}
      loadingAll={loadingAll}
      emptyIcon={icon}
      emptyMessage={emptyMessage}
      emptyAction={emptyAction}
      table={
        <ListTable
          label={title}
          view={view}
          rows={rows}
          rowId={rowId}
          rowName={rowName}
          selection={selection}
          href={(entry) => cells(entry).href}
          busy={loadingAll}
        />
      }
      footer={
        <>
          {partial ? <SortReach count={rows.length} /> : null}
          <BulkBar
            rows={rows}
            selection={selection}
            rowId={rowId}
            rowName={rowName}
            noun={noun}
            actions={bulk}
            onExport={(chosen) => exportRows(file, view.visible, chosen)}
            onDone={refresh}
          />
        </>
      }
    />
  );
}
