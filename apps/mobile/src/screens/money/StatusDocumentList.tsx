//! The invoice and bill lists (requirement 3.1): status filters with their
//! totals, a search, and a status per row in a picture and in words. Statuses,
//! totals and amounts are the server's (`commercial/list_with_status` and
//! `status_totals`); nothing is summed here.

import React, { useState } from "react";
import { useInfiniteQuery, useQuery } from "@tanstack/react-query";
import { useRouter } from "expo-router";
import {
  DOCUMENT_SORTS,
  formatAmount,
  scaledMoney,
  type DocumentSort,
} from "@finops/api-client";
import {
  Button,
  DataCard,
  FilterChips,
  ListRow,
  type BadgeTone,
  type FilterChip,
  PaginationLoadMore,
  Badge,
  RecordTable,
  useWideLayout,
} from "@finops/ui-native";
import type { IconName } from "@finops/icons";

import { usePrimaryBook } from "../../lib/finance";
import { stale, workspaceKeys } from "../../lib/query";
import {
  listWithStatus,
  statusTotals,
  type DisplayStatus,
  type DocumentKind,
  type StatusDocument,
  type StatusTotal,
} from "../../lib/standard";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { listCommercialContacts } from "./api";
import { partyName } from "./shared";
import { OrderPicker } from "../../components/order-picker";
import { documentOrders, useListOrder } from "../../lib/list-order";

export const STATUS_LOOK: Record<
  DisplayStatus,
  { label: string; icon: IconName; tone: BadgeTone }
> = {
  DRAFT: { label: "Draft", icon: "document", tone: "neutral" },
  AWAITING_APPROVAL: {
    label: "Awaiting approval",
    icon: "shield",
    tone: "warning",
  },
  AWAITING_PAYMENT: { label: "Awaiting payment", icon: "clock", tone: "info" },
  OVERDUE: { label: "Overdue", icon: "warning", tone: "danger" },
  PAID: { label: "Paid", icon: "check", tone: "success" },
  VOID: { label: "Void", icon: "close", tone: "neutral" },
  ISSUED: { label: "Issued", icon: "receipt", tone: "info" },
};

/** The filters in the order the work moves. The ones every business has are
 * always offered; the rest appear once there is something in them. */
const ORDER: { bucket: DisplayStatus; always: boolean }[] = [
  { bucket: "DRAFT", always: true },
  { bucket: "AWAITING_APPROVAL", always: false },
  { bucket: "AWAITING_PAYMENT", always: true },
  { bucket: "OVERDUE", always: true },
  { bucket: "PAID", always: true },
  { bucket: "VOID", always: false },
];

type Filter = DisplayStatus | "ALL";

export function statusChips(totals: StatusTotal[]): FilterChip<Filter>[] {
  const chips: FilterChip<Filter>[] = [
    { value: "ALL", label: "All", icon: "receipt" },
  ];
  for (const { bucket, always } of ORDER) {
    const rows = totals.filter((t) => t.bucket === bucket && t.count > 0);
    if (!always && rows.length === 0) continue;
    chips.push({
      value: bucket,
      label: STATUS_LOOK[bucket].label,
      icon: STATUS_LOOK[bucket].icon,
      details: rows.map(
        (t) => `${t.count} · ${formatAmount(t.total, t.currency)}`,
      ),
    });
  }
  return chips;
}

export function StatusDocumentList({
  kind,
}: {
  kind: DocumentKind;
}): React.JSX.Element {
  const router = useRouter();
  const wide = useWideLayout();
  const tenant = useActiveTenant();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const [filter, setFilter] = useState<Filter>("ALL");
  const [search, setSearch] = useState("");
  const invoice = kind === "INVOICE";
  const noun = invoice ? "invoices" : "bills";
  const ordering = useListOrder<DocumentSort>(
    DOCUMENT_SORTS,
    documentOrders(invoice ? "Customer" : "Vendor"),
  );
  // Keyed under the roots the invoice and bill writes already invalidate.
  const root = [
    ...(invoice
      ? workspaceKeys.moneyIn(tenant)
      : [...workspaceKeys.tenant(tenant), "money-out"]),
    "documents",
    bookId,
  ];

  const contacts = useQuery({
    queryKey: [...root, "parties"],
    staleTime: stale.accounts,
    queryFn: ({ signal }) =>
      listCommercialContacts(invoice ? "CUSTOMER" : "VENDOR", { signal }),
  });
  const totals = useQuery({
    queryKey: [...root, "totals"],
    staleTime: stale.overview,
    enabled: book.data !== undefined,
    queryFn: ({ signal }) => statusTotals(kind, bookId, { signal }),
  });
  const list = useInfiniteQuery({
    queryKey: [...root, "list", filter, search.trim(), ordering.params],
    staleTime: stale.overview,
    enabled: book.data !== undefined,
    queryFn: ({ pageParam, signal }) =>
      listWithStatus(
        {
          kind,
          bucket: filter === "ALL" ? null : filter,
          q: search,
          ...ordering.params,
          cursor: pageParam || null,
        },
        bookId,
        { signal },
      ),
    initialPageParam: "",
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const items = list.data?.pages.flatMap((page) => page.items) ?? [];

  const open = (doc: StatusDocument): (() => void) | undefined => {
    const route = invoice
      ? `/money/invoices/${doc.header_id}`
      : doc.bill_id
        ? `/money/bills/${doc.bill_id}`
        : null;
    return route ? () => router.push(route as never) : undefined;
  };

  const wordsOf = (doc: StatusDocument) => {
    const total =
      doc.status === "DRAFT" && doc.lines_gross_total
        ? doc.lines_gross_total
        : doc.gross_total;
    return {
      look: STATUS_LOOK[doc.display_status] ?? STATUS_LOOK.ISSUED,
      party: doc.party_name ?? partyName(contacts.data, doc.party_id),
      number: doc.document_number ?? doc.temporary_ref ?? "Draft",
      date: doc.due_date
        ? `Due ${shortDate(doc.due_date)}`
        : doc.issue_date
          ? shortDate(doc.issue_date)
          : null,
      total,
      part:
        doc.outstanding_amount != null &&
        scaledMoney(doc.outstanding_amount) !== scaledMoney(total) &&
        (doc.display_status === "AWAITING_PAYMENT" ||
          doc.display_status === "OVERDUE"),
    };
  };

  return (
    <>
      <FilterChips
        options={statusChips(totals.data ?? [])}
        value={filter}
        onChange={setFilter}
      />
      {totals.isError && !list.isError ? (
        <Button
          variant="ghost"
          size="sm"
          icon="refresh"
          onPress={() => void totals.refetch()}
        >
          Load totals again
        </Button>
      ) : null}
      {wide ? null : <OrderPicker ordering={ordering} />}
      <DataCard
        filter={{
          search,
          onSearchChange: setSearch,
          searchPlaceholder: `Search ${noun}…`,
        }}
        loading={list.isLoading || book.isLoading}
        error={list.error ? { message: queryError(list.error) } : null}
        onRetry={() => {
          void list.refetch();
          void totals.refetch();
        }}
        empty={{
          icon: invoice ? "money-in" : "money-out",
          title:
            filter === "ALL" && !search.trim()
              ? `No ${noun} yet`
              : `No ${noun} match`,
        }}
        footer={
          list.hasNextPage ? (
            <PaginationLoadMore
              hasMore
              pending={list.isFetchingNextPage}
              onLoadMore={() => void list.fetchNextPage()}
              label="Show more"
            />
          ) : undefined
        }
      >
        {wide && items.length > 0
          ? [
              <RecordTable
                key="table"
                accessibilityLabel={invoice ? "Invoices" : "Bills"}
                rows={items}
                rowId={(doc) => doc.header_id}
                onPressRow={(doc) => open(doc)?.()}
                columns={[
                  {
                    id: "party",
                    label: invoice ? "Customer" : "Vendor",
                    ...ordering.heading("contact"),
                    flex: 2,
                    cell: (doc) => wordsOf(doc).party,
                  },
                  {
                    id: "number",
                    label: "Number",
                    ...ordering.heading("number"),
                    cell: (doc) => wordsOf(doc).number,
                  },
                  {
                    id: "date",
                    label: "Date",
                    ...ordering.heading("due"),
                    cell: (doc) => wordsOf(doc).date,
                  },
                  {
                    id: "status",
                    label: "Status",
                    ...ordering.heading("status"),
                    flex: 1.5,
                    cell: (doc) => wordsOf(doc).look.label,
                    render: (doc) => (
                      <Badge tone={wordsOf(doc).look.tone}>
                        {wordsOf(doc).look.label}
                      </Badge>
                    ),
                  },
                  {
                    id: "due",
                    label: "Still due",
                    numeric: true,
                    cell: (doc) =>
                      wordsOf(doc).part
                        ? formatAmount(doc.outstanding_amount, doc.currency)
                        : null,
                  },
                  {
                    id: "total",
                    label: "Total",
                    ...ordering.heading("total"),
                    numeric: true,
                    cell: (doc) =>
                      formatAmount(wordsOf(doc).total, doc.currency),
                  },
                ]}
              />,
            ]
          : items.map((doc) => {
              const { look, party, number, date, total, part } = wordsOf(doc);
              return (
                <ListRow
                  key={doc.header_id}
                  icon={look.icon}
                  title={party}
                  // The date keeps together when the line wraps.
                  subtitle={[number, date?.replace(/ /g, "\u00a0")]
                    .filter(Boolean)
                    .join(" · ")}
                  status={{ label: look.label, tone: look.tone }}
                  trailingTop={formatAmount(total, doc.currency)}
                  trailingBottom={
                    part
                      ? `${formatAmount(doc.outstanding_amount, doc.currency)} due`
                      : undefined
                  }
                  onPress={open(doc)}
                />
              );
            })}
      </DataCard>
    </>
  );
}
