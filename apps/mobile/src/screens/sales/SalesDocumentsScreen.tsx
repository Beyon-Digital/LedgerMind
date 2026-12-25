//! Quotes and credit notes: totals by status, status tabs that follow the data,
//! a search, and a native row per document with its status in words. Totals and
//! amounts are the server's; nothing is summed here.

import React, { useState } from "react";
import { StyleSheet, View } from "react-native";
import { useInfiniteQuery, useQuery } from "@tanstack/react-query";
import { useRouter } from "expo-router";
import { formatMoney } from "@finops/api-client";
import {
  Button,
  NText,
  SearchField,
  StatusTabs,
  useTheme,
  useWideLayout,
} from "@finops/ui-native";

import { ScreenShell } from "../../components/shell";
import { usePrimaryBook } from "../../lib/finance";
import { stale, workspaceKeys } from "../../lib/query";
import {
  listSalesDocuments,
  salesStatusTotals,
  type SalesDocumentKind,
} from "../../lib/sales";
import type {
  DisplayStatus,
  StatusDocument,
  StatusTotal,
} from "../../lib/standard";
import { shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { STATUS_LOOK } from "../money/StatusDocumentList";
import { SalesList } from "./parts";
import { DOCUMENT_SORTS, type DocumentSort } from "@finops/api-client";
import { OrderPicker } from "../../components/order-picker";
import { documentOrders, useListOrder } from "../../lib/list-order";

const KINDS = {
  QUOTE: {
    title: "Quotes",
    noun: "quotes",
    create: "New quote",
    createRoute: "/sales/quotes/new",
    record: (id: string) => `/sales/quotes/${id}`,
  },
  CREDIT_NOTE: {
    title: "Credit notes",
    noun: "credit notes",
    create: "New credit note",
    createRoute: "/sales/credit-notes/new",
    // A credit note shares the invoice's detail screen, as on the web.
    record: (id: string) => `/money/invoices/${id}`,
  },
} as const;

const TAB_ORDER: DisplayStatus[] = [
  "DRAFT",
  "AWAITING_APPROVAL",
  "AWAITING_PAYMENT",
  "OVERDUE",
  "PAID",
  "ISSUED",
  "VOID",
];

/** The statuses worth a total at the top: what is still to be done. */
const TOTAL_ORDER: DisplayStatus[] = [
  "OVERDUE",
  "AWAITING_PAYMENT",
  "AWAITING_APPROVAL",
  "DRAFT",
  "ISSUED",
];

type Filter = DisplayStatus | "ALL";

function Totals({ totals }: { totals: StatusTotal[] }): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <View>
      {TOTAL_ORDER.flatMap((bucket) => {
        const rows = totals.filter((t) => t.bucket === bucket && t.count > 0);
        if (!rows.length) return [];
        const count = rows.reduce((sum, row) => sum + row.count, 0);
        return [
          <View key={bucket} style={styles.total}>
            <NText variant="small" color={colors.textSecondary}>
              {`${STATUS_LOOK[bucket].label} · ${count}`}
            </NText>
            <View style={styles.amounts}>
              {rows.map((row) => (
                <NText
                  key={row.currency}
                  variant="smallMedium"
                  color={colors.textPrimary}
                  style={styles.amount}
                >
                  {formatMoney(row.total, row.currency)}
                </NText>
              ))}
            </View>
          </View>,
        ];
      })}
    </View>
  );
}

export function SalesDocumentsScreen({
  kind,
}: {
  kind: SalesDocumentKind;
}): React.JSX.Element {
  const words = KINDS[kind];
  const router = useRouter();
  const tenant = useActiveTenant();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const [filter, setFilter] = useState<Filter>("ALL");
  const [search, setSearch] = useState("");
  const q = search.trim();
  const wide = useWideLayout();
  const ordering = useListOrder<DocumentSort>(
    DOCUMENT_SORTS,
    documentOrders("Customer"),
  );
  const root = [...workspaceKeys.moneyIn(tenant), "list", kind, bookId];

  const totals = useQuery({
    queryKey: [...root, "totals"],
    staleTime: stale.feed,
    enabled: book.data !== undefined,
    queryFn: ({ signal }) => salesStatusTotals(kind, bookId, { signal }),
  });
  const list = useInfiniteQuery({
    queryKey: [...root, "rows", filter, q, ordering.params],
    staleTime: stale.feed,
    enabled: book.data !== undefined,
    initialPageParam: "",
    queryFn: ({ pageParam, signal }) =>
      listSalesDocuments(
        kind,
        {
          bucket: filter === "ALL" ? null : filter,
          q,
          ...ordering.params,
          cursor: pageParam || null,
        },
        bookId,
        { signal },
      ),
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const rows = list.data?.pages.flatMap((page) => page.items) ?? [];

  // Tabs follow the data; without the totals every status is offered.
  const present = new Set(
    (totals.data ?? []).filter((t) => t.count > 0).map((t) => t.bucket),
  );
  const tabs: { value: Filter; label: string }[] = [
    { value: "ALL", label: "All" },
    ...TAB_ORDER.filter(
      (s) => totals.isError || present.has(s) || s === filter,
    ).map((s) => ({ value: s as Filter, label: STATUS_LOOK[s].label })),
  ];

  const create = () => router.push(words.createRoute as never);
  const refresh = async () => {
    if (book.isError) await book.refetch();
    else await Promise.all([list.refetch(), totals.refetch()]);
  };

  return (
    <ScreenShell
      title={words.title}
      scroll={false}
      bleed
      headerActions={[{ icon: "plus", label: words.create, onPress: create }]}
    >
      <View style={styles.above}>
        <Totals totals={totals.data ?? []} />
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
        {tabs.length > 1 ? (
          <StatusTabs options={tabs} value={filter} onChange={setFilter} />
        ) : null}
        <SearchField
          value={search}
          onChangeText={setSearch}
          placeholder={`Search ${words.noun}`}
          accessibilityLabel={`Search ${words.noun}`}
        />
        {wide ? null : <OrderPicker ordering={ordering} />}
      </View>
      <SalesList
        query={
          book.isError ? { ...list, isError: true, error: book.error } : list
        }
        count={rows.length}
        noun={words.noun}
        filtered={filter !== "ALL" || q !== ""}
        icon="document"
        onRefresh={refresh}
        emptyAction={
          <Button variant="secondary" onPress={create}>
            {words.create}
          </Button>
        }
        rows={rows}
        rowId={(doc) => doc.header_id}
        onPressRow={(doc) => () =>
          router.push(words.record(doc.header_id) as never)
        }
        row={(doc) => ({
          title: partyOf(doc) || numberOf(doc),
          subtitle: [partyOf(doc) ? numberOf(doc) : null, dateOf(doc)]
            .filter(Boolean)
            .join(" · "),
          amount: amountOf(doc),
          value: statusOf(doc),
          tone: doc.display_status === "OVERDUE" ? "danger" : "neutral",
        })}
        columns={[
          {
            id: "party",
            label: "Customer",
            ...ordering.heading("contact"),
            flex: 2,
            cell: (doc) => partyOf(doc) || numberOf(doc),
          },
          {
            id: "number",
            label: "Number",
            ...ordering.heading("number"),
            cell: numberOf,
          },
          {
            id: "date",
            label: "Date",
            ...ordering.heading("due"),
            cell: dateOf,
          },
          {
            id: "status",
            label: "Status",
            ...ordering.heading("status"),
            cell: statusOf,
          },
          {
            id: "amount",
            label: "Amount",
            ...ordering.heading("total"),
            numeric: true,
            cell: amountOf,
          },
        ]}
      />
    </ScreenShell>
  );
}

const numberOf = (doc: StatusDocument): string =>
  doc.document_number ?? doc.temporary_ref ?? "Draft";
const partyOf = (doc: StatusDocument): string => doc.party_name?.trim() ?? "";
const dateOf = (doc: StatusDocument): string | null =>
  doc.due_date
    ? `Due ${shortDate(doc.due_date)}`
    : doc.issue_date
      ? shortDate(doc.issue_date)
      : null;
const statusOf = (doc: StatusDocument): string =>
  STATUS_LOOK[doc.display_status]?.label ?? "Issued";
const amountOf = (doc: StatusDocument): string =>
  formatMoney(
    doc.status === "DRAFT" && doc.lines_gross_total
      ? doc.lines_gross_total
      : doc.gross_total,
    doc.currency,
  );

export function QuotesScreen(): React.JSX.Element {
  return <SalesDocumentsScreen kind="QUOTE" />;
}

export function CreditNotesScreen(): React.JSX.Element {
  return <SalesDocumentsScreen kind="CREDIT_NOTE" />;
}

const styles = StyleSheet.create({
  above: { paddingHorizontal: 16, gap: 10, paddingBottom: 6 },
  total: {
    flexDirection: "row",
    flexWrap: "wrap",
    justifyContent: "space-between",
    columnGap: 12,
  },
  amounts: { alignItems: "flex-end" },
  amount: { fontVariant: ["tabular-nums"] },
});
