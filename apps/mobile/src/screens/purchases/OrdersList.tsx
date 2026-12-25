//! The orders placed with vendors, filtered by status and vendor. A row states
//! its status in words and opens the order.

import React, { useState } from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";
import { useInfiniteQuery } from "@tanstack/react-query";
import { formatMoney } from "@finops/api-client";
import { EmptyState, ErrorState } from "@finops/ui-native";

import { RecordRows } from "../../components/record-rows";
import { SearchPicker } from "../../components/search-picker";
import { usePartyOptions } from "../../lib/pickers";
import {
  BILLING,
  LIFECYCLE,
  listPurchaseOrders,
  orderKeys,
  receiptProgress,
  type PoLifecycle,
} from "../../lib/purchase-orders";
import { stale } from "../../lib/query";
import { fmtDate } from "../../lib/workbench";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { Loading } from "./shared";

export function OrdersList(): React.JSX.Element {
  const router = useRouter();
  const tenant = useActiveTenant();
  const vendors = usePartyOptions("VENDOR");
  const [lifecycle, setLifecycle] = useState("");
  const [vendorId, setVendorId] = useState("");
  const list = useInfiniteQuery({
    queryKey: orderKeys.list(tenant, lifecycle, vendorId),
    staleTime: stale.overview,
    initialPageParam: "",
    queryFn: ({ pageParam, signal }) =>
      listPurchaseOrders(
        {
          lifecycle: (lifecycle || null) as PoLifecycle | null,
          party_id: vendorId || null,
          cursor: pageParam || null,
        },
        { signal },
      ),
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const rows = list.data?.pages.flatMap((page) => page.items) ?? [];
  const filtered = lifecycle !== "" || vendorId !== "";

  return (
    <View style={{ flex: 1, gap: 8 }}>
      <View style={{ flexDirection: "row", gap: 8, paddingHorizontal: 16 }}>
        <View style={{ flex: 1 }}>
          <SearchPicker
            label="Status"
            placeholder="All statuses"
            clearLabel="All statuses"
            value={lifecycle}
            options={Object.entries(LIFECYCLE).map(([value, look]) => ({
              value,
              label: look.label,
            }))}
            onChange={setLifecycle}
          />
        </View>
        <View style={{ flex: 1 }}>
          <SearchPicker
            label="Vendor"
            placeholder="All vendors"
            clearLabel="All vendors"
            value={vendorId}
            options={vendors}
            onChange={setVendorId}
          />
        </View>
      </View>
      {list.isLoading ? (
        <Loading />
      ) : list.isError && rows.length === 0 ? (
        <ErrorState
          title="Couldn’t load orders"
          body={queryError(list.error)}
          onRetry={() => void list.refetch()}
        />
      ) : rows.length === 0 ? (
        <EmptyState
          icon={filtered ? "filter" : "procurement"}
          title={
            filtered
              ? "No orders match these filters"
              : "No purchase orders yet"
          }
        />
      ) : (
        <RecordRows
          label="Purchase orders"
          rows={rows}
          more={list}
          onRefresh={async () => {
            await list.refetch();
          }}
          rowId={(order) => order.po_id}
          onPressRow={(order) => () =>
            router.push(`/purchases/orders/${order.po_id}` as never)
          }
          row={(order) => ({
            title: order.vendor_name ?? "Vendor",
            subtitle: [
              order.po_ref,
              fmtDate(order.created_at),
              receiptProgress(order),
              BILLING[order.billing_state],
            ]
              .filter(Boolean)
              .join(" · "),
            amount: formatMoney(order.committed_total, order.currency),
            value: LIFECYCLE[order.lifecycle].label,
            tone: LIFECYCLE[order.lifecycle].tone,
          })}
          columns={[
            {
              id: "party",
              label: "Vendor",
              flex: 2,
              cell: (order) => order.vendor_name ?? "Vendor",
            },
            { id: "number", label: "Number", cell: (order) => order.po_ref },
            {
              id: "date",
              label: "Date",
              flex: 1.2,
              cell: (order) => fmtDate(order.created_at),
            },
            {
              id: "received",
              label: "Received",
              cell: (order) =>
                order.lifecycle === "DRAFT"
                  ? null
                  : `${order.lines_received} of ${order.line_count} lines`,
            },
            {
              id: "status",
              label: "Status",
              flex: 1.9,
              cell: (order) => LIFECYCLE[order.lifecycle].label,
            },
            {
              id: "amount",
              label: "Amount",
              numeric: true,
              cell: (order) =>
                formatMoney(order.committed_total, order.currency),
            },
          ]}
        />
      )}
    </View>
  );
}
