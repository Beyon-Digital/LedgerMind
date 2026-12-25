//! Purchases → Payments made (`settlements/list_payments`). A row opens the
//! contact the money moved with.

import React, { useState } from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";
import { useInfiniteQuery } from "@tanstack/react-query";
import { formatMoney } from "@finops/api-client";
import { Button, EmptyState, ErrorState, SearchField } from "@finops/ui-native";

import { RecordRows } from "../../components/record-rows";
import { ScreenShell } from "../../components/shell";
import { listPaymentsMade, purchaseKeys } from "../../lib/purchases";
import { stale } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { Loading } from "./shared";

const words = (value: string) => {
  const lower = value.toLowerCase().replace(/_/g, " ");
  return lower.charAt(0).toUpperCase() + lower.slice(1);
};

export function PaymentsMadeScreen(): React.JSX.Element {
  const router = useRouter();
  const tenant = useActiveTenant();
  const [search, setSearch] = useState("");
  const q = search.trim();
  const list = useInfiniteQuery({
    queryKey: [...purchaseKeys.payments(tenant), q],
    staleTime: stale.feed,
    initialPageParam: "",
    queryFn: ({ pageParam, signal }) =>
      listPaymentsMade({ q, cursor: pageParam }, { signal }),
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const rows = list.data?.pages.flatMap((page) => page.items) ?? [];
  const pay = () => router.push("/payments" as never);

  return (
    <ScreenShell
      route="/purchases/payments"
      title="Payments made"
      scroll={false}
      bleed
      headerActions={[{ icon: "plus", label: "Pay bills", onPress: pay }]}
    >
      <View style={{ paddingHorizontal: 16, paddingBottom: 8 }}>
        <SearchField
          accessibilityLabel="Search payments"
          placeholder="Search payments"
          value={search}
          onChangeText={setSearch}
        />
      </View>
      {list.isLoading ? (
        <Loading />
      ) : list.isError && rows.length === 0 ? (
        <ErrorState
          title="Couldn’t load payments"
          body={queryError(list.error)}
          onRetry={() => void list.refetch()}
        />
      ) : rows.length === 0 ? (
        <EmptyState
          icon={q ? "search" : "money-out"}
          title={q ? "No matches" : "No payments made yet"}
          action={
            q ? undefined : (
              <Button variant="secondary" onPress={pay}>
                Pay bills
              </Button>
            )
          }
        />
      ) : (
        <RecordRows
          label="Payments made"
          rows={rows}
          more={list}
          onRefresh={async () => {
            await list.refetch();
          }}
          rowId={(row) => row.payment_id}
          onPressRow={(row) =>
            row.party_id
              ? () => router.push(`/contacts/${row.party_id}` as never)
              : undefined
          }
          row={(row) => ({
            title: row.party_name ?? "No contact",
            subtitle: [
              shortDate(row.payment_date),
              row.method ? words(row.method) : null,
              row.reference,
            ]
              .filter(Boolean)
              .join(" · "),
            amount: formatMoney(row.amount, row.currency),
            value: row.status === "REVERSED" ? "Reversed" : undefined,
            tone: row.status === "REVERSED" ? "danger" : "neutral",
          })}
          columns={[
            {
              id: "party",
              label: "Vendor",
              flex: 2,
              cell: (row) => row.party_name ?? "No contact",
            },
            {
              id: "date",
              label: "Date",
              cell: (row) => shortDate(row.payment_date),
            },
            {
              id: "method",
              label: "Method",
              cell: (row) => (row.method ? words(row.method) : null),
            },
            {
              id: "reference",
              label: "Reference",
              cell: (row) => row.reference,
            },
            {
              id: "status",
              label: "Status",
              cell: (row) =>
                row.status === "REVERSED" ? "Reversed" : "Recorded",
            },
            {
              id: "amount",
              label: "Amount",
              numeric: true,
              cell: (row) => formatMoney(row.amount, row.currency),
            },
          ]}
        />
      )}
    </ScreenShell>
  );
}
