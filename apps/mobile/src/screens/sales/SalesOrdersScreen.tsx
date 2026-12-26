//! Sales → Sales orders: filtered by status and customer, with a search. A row
//! says its status and how much has been delivered.

import React, { useState } from "react";
import { StyleSheet, View } from "react-native";
import { useInfiniteQuery } from "@tanstack/react-query";
import { useRouter } from "expo-router";
import { formatMoney } from "@finops/api-client";
import {
  Button,
  FilterChips,
  SearchField,
  type FilterChip,
} from "@finops/ui-native";
import type { IconName } from "@finops/icons";

import { SearchPicker } from "../../components/search-picker";
import { ScreenShell } from "../../components/shell";
import { useCan } from "../../lib/items";
import { usePartyOptions } from "../../lib/pickers";
import { stale } from "../../lib/query";
import {
  deliveryProgress,
  LIFECYCLE_WORDS,
  listSalesOrders,
  salesOrderKeys,
  type SalesLifecycle,
} from "../../lib/sales";
import { shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { SalesList } from "./parts";

type Filter = SalesLifecycle | "ALL";

const ICONS: Record<SalesLifecycle, IconName> = {
  DRAFT: "document",
  CONFIRMED: "receipt",
  PARTIALLY_DELIVERED: "clock",
  DELIVERED: "check",
  CLOSED: "close",
  CANCELLED: "close",
};

const CHIPS: FilterChip<Filter>[] = [
  { value: "ALL", label: "All", icon: "document" },
  ...(Object.keys(ICONS) as SalesLifecycle[]).map((value) => ({
    value: value as Filter,
    label: LIFECYCLE_WORDS[value],
    icon: ICONS[value],
  })),
];

export function SalesOrdersScreen(): React.JSX.Element {
  const router = useRouter();
  const tenant = useActiveTenant();
  const customers = usePartyOptions("CUSTOMER");
  const [status, setStatus] = useState<Filter>("ALL");
  const [partyId, setPartyId] = useState("");
  const [search, setSearch] = useState("");
  const q = search.trim();
  const list = useInfiniteQuery({
    queryKey: salesOrderKeys.list(tenant, status, partyId, q),
    staleTime: stale.feed,
    initialPageParam: "",
    queryFn: ({ pageParam, signal }) =>
      listSalesOrders(
        {
          lifecycle: status === "ALL" ? null : status,
          partyId: partyId || null,
          q,
          cursor: pageParam || null,
        },
        { signal },
      ),
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const rows = list.data?.pages.flatMap((page) => page.items) ?? [];
  const mayCreate = useCan()("sales.order.create");
  const create = () => router.push("/sales/orders/new" as never);

  return (
    <ScreenShell
      title="Sales orders"
      scroll={false}
      bleed
      headerActions={
        mayCreate
          ? [{ icon: "plus", label: "New sales order", onPress: create }]
          : []
      }
    >
      <View style={styles.above}>
        <FilterChips options={CHIPS} value={status} onChange={setStatus} />
        <SearchPicker
          label="Customer"
          value={partyId}
          placeholder="All customers"
          options={customers}
          onChange={setPartyId}
          clearLabel="All customers"
        />
        <SearchField
          value={search}
          onChangeText={setSearch}
          placeholder="Search sales orders"
          accessibilityLabel="Search sales orders"
        />
      </View>
      <SalesList
        query={list}
        count={rows.length}
        noun="sales orders"
        filtered={status !== "ALL" || partyId !== "" || q !== ""}
        icon="document"
        emptyAction={
          mayCreate ? (
            <Button variant="secondary" onPress={create}>
              New sales order
            </Button>
          ) : undefined
        }
        onRefresh={async () => {
          await list.refetch();
        }}
        rows={rows}
        rowId={(order) => order.sales_order_id}
        onPressRow={(order) => () =>
          router.push(
            `/sales/orders/${encodeURIComponent(order.sales_order_id)}` as never,
          )
        }
        row={(order) => ({
          title: order.customer_name ?? "Customer",
          subtitle: [
            order.order_number ?? "Not numbered yet",
            shortDate(order.order_date),
            deliveryProgress(order),
          ].join(" · "),
          amount: formatMoney(order.ordered_total, order.currency),
          value: LIFECYCLE_WORDS[order.lifecycle],
          tone: order.lifecycle === "DELIVERED" ? "success" : "neutral",
        })}
        columns={[
          {
            id: "party",
            label: "Customer",
            flex: 2,
            cell: (order) => order.customer_name ?? "Customer",
          },
          {
            id: "number",
            label: "Number",
            cell: (order) => order.order_number ?? "Not numbered yet",
          },
          {
            id: "date",
            label: "Date",
            cell: (order) => shortDate(order.order_date),
          },
          {
            id: "delivery",
            label: "Delivery",
            cell: (order) =>
              order.lifecycle === "DRAFT"
                ? null
                : `${order.lines_delivered} of ${order.line_count} lines`,
          },
          {
            id: "status",
            label: "Status",
            flex: 1.2,
            cell: (order) => LIFECYCLE_WORDS[order.lifecycle],
          },
          {
            id: "amount",
            label: "Amount",
            numeric: true,
            cell: (order) => formatMoney(order.ordered_total, order.currency),
          },
        ]}
      />
    </ScreenShell>
  );
}

const styles = StyleSheet.create({
  above: { paddingHorizontal: 16, gap: 10, paddingBottom: 6 },
});
