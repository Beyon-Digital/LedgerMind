//! Purchases → Vendor credits: what vendors have credited back, with totals by
//! status, status tabs and search. A row opens the shared document screen.
//! Statuses, totals and amounts are the server's; nothing is summed here.

import React, { useState } from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";
import { useInfiniteQuery, useQuery } from "@tanstack/react-query";
import { formatMoney } from "@finops/api-client";
import {
  Button,
  EmptyState,
  ErrorState,
  NText,
  SearchField,
  StatusTabs,
  useTheme,
  useWideLayout,
} from "@finops/ui-native";

import { RecordRows } from "../../components/record-rows";
import { ScreenShell } from "../../components/shell";
import { usePrimaryBook } from "../../lib/finance";
import { getCapabilityScope } from "../../lib/preferences";
import {
  listVendorCredits,
  purchaseKeys,
  vendorCreditTotals,
  type VendorCreditRow,
} from "../../lib/purchases";
import { stale, workspaceKeys } from "../../lib/query";
import type { DisplayStatus } from "../../lib/standard";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { STATUS_LOOK } from "../money/StatusDocumentList";
import { Loading } from "./shared";
import { DOCUMENT_SORTS, type DocumentSort } from "@finops/api-client";
import { OrderPicker } from "../../components/order-picker";
import { documentOrders, useListOrder } from "../../lib/list-order";

const ORDER: DisplayStatus[] = [
  "DRAFT",
  "AWAITING_APPROVAL",
  "ISSUED",
  "PAID",
  "VOID",
];

type Filter = DisplayStatus | "ALL";

const amountOf = (row: VendorCreditRow) =>
  formatMoney(
    row.status === "DRAFT" && row.lines_gross_total
      ? row.lines_gross_total
      : row.gross_total,
    row.currency,
  );

const refOf = (row: VendorCreditRow) =>
  row.document_number ?? row.temporary_ref ?? "Draft";

export function VendorCreditsScreen(): React.JSX.Element {
  const router = useRouter();
  const { colors } = useTheme();
  const tenant = useActiveTenant();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const [filter, setFilter] = useState<Filter>("ALL");
  const [search, setSearch] = useState("");
  const q = search.trim();
  const wide = useWideLayout();
  const ordering = useListOrder<DocumentSort>(
    DOCUMENT_SORTS,
    documentOrders("Vendor"),
  );
  const root = purchaseKeys.vendorCredits(tenant, bookId);

  const scope = useQuery({
    queryKey: workspaceKeys.capabilities(tenant),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => getCapabilityScope({ signal }),
  });
  const canAdd =
    scope.data?.granted_capabilities.includes("bill:approve") === true;
  const totals = useQuery({
    queryKey: [...root, "totals"],
    staleTime: stale.feed,
    enabled: book.data !== undefined,
    queryFn: ({ signal }) => vendorCreditTotals(bookId, { signal }),
  });
  const list = useInfiniteQuery({
    queryKey: [...root, "list", filter, q, ordering.params],
    staleTime: stale.feed,
    enabled: book.data !== undefined,
    initialPageParam: "",
    queryFn: ({ pageParam, signal }) =>
      listVendorCredits(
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
  const counted = (totals.data ?? []).filter((t) => t.count > 0);
  const present = new Set(counted.map((t) => t.bucket));
  // Tabs follow the data.
  const tabs = ORDER.filter((s) => present.has(s) || s === filter);
  const add = () => router.push("/purchases/vendor-credits/new" as never);
  const refresh = async () => {
    await Promise.all([list.refetch(), totals.refetch()]);
  };
  const filtered = filter !== "ALL" || q !== "";

  return (
    <ScreenShell
      route="/purchases/vendor-credits"
      title="Vendor credits"
      scroll={false}
      bleed
      headerActions={
        canAdd
          ? [{ icon: "plus", label: "New vendor credit", onPress: add }]
          : undefined
      }
    >
      <View style={{ paddingHorizontal: 16, paddingBottom: 8, gap: 8 }}>
        {counted.map((t) => (
          <NText
            key={`${t.bucket}-${t.currency}`}
            variant="small"
            color={colors.textSecondary}
            style={{ fontVariant: ["tabular-nums"] }}
          >
            {`${STATUS_LOOK[t.bucket].label} · ${t.count} · ${formatMoney(t.total, t.currency)}`}
          </NText>
        ))}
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
        {tabs.length > 1 || filter !== "ALL" ? (
          <StatusTabs<Filter>
            value={filter}
            onChange={setFilter}
            options={[
              { value: "ALL", label: "All" },
              ...tabs.map((s) => ({ value: s, label: STATUS_LOOK[s].label })),
            ]}
          />
        ) : null}
        <SearchField
          accessibilityLabel="Search vendor credits"
          placeholder="Search vendor credits"
          value={search}
          onChangeText={setSearch}
        />
        {wide ? null : <OrderPicker ordering={ordering} />}
      </View>
      {list.isLoading || book.isLoading ? (
        <Loading />
      ) : list.isError && rows.length === 0 ? (
        <ErrorState
          title="Couldn’t load vendor credits"
          body={queryError(list.error)}
          onRetry={() => void refresh()}
        />
      ) : rows.length === 0 ? (
        <EmptyState
          icon={filtered ? "search" : "document"}
          title={filtered ? "No matches" : "No vendor credits yet"}
          action={
            !filtered && canAdd ? (
              <Button variant="secondary" onPress={add}>
                New vendor credit
              </Button>
            ) : undefined
          }
        />
      ) : (
        <RecordRows
          label="Vendor credits"
          rows={rows}
          more={list}
          onRefresh={refresh}
          rowId={(row) => row.header_id}
          onPressRow={(row) => () =>
            router.push(`/money/invoices/${row.header_id}` as never)
          }
          row={(row) => ({
            title: row.party_name ?? refOf(row),
            subtitle: [
              refOf(row),
              row.issue_date ? shortDate(row.issue_date) : null,
            ]
              .filter(Boolean)
              .join(" · "),
            amount: amountOf(row),
            value: STATUS_LOOK[row.display_status]?.label ?? "Issued",
          })}
          columns={[
            {
              id: "party",
              label: "Vendor",
              ...ordering.heading("contact"),
              flex: 2,
              cell: (row) => row.party_name ?? refOf(row),
            },
            {
              id: "number",
              label: "Number",
              ...ordering.heading("number"),
              cell: refOf,
            },
            {
              id: "date",
              label: "Date",
              ...ordering.heading("issued"),
              cell: (row) =>
                row.issue_date ? shortDate(row.issue_date) : null,
            },
            {
              id: "status",
              label: "Status",
              ...ordering.heading("status"),
              cell: (row) => STATUS_LOOK[row.display_status]?.label ?? "Issued",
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
      )}
    </ScreenShell>
  );
}
