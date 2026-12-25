//! Sales → Payments received. A row opens the contact the money came from.

import React, { useState } from "react";
import { View } from "react-native";
import { useInfiniteQuery } from "@tanstack/react-query";
import { useRouter } from "expo-router";
import { formatMoney } from "@finops/api-client";
import { Button, SearchField } from "@finops/ui-native";

import { ScreenShell } from "../../components/shell";
import { stale, workspaceKeys } from "../../lib/query";
import { listPaymentsReceived } from "../../lib/sales";
import { shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { SalesList } from "./parts";

const words = (value: string) => {
  const lower = value.toLowerCase().replace(/_/g, " ");
  return lower.charAt(0).toUpperCase() + lower.slice(1);
};

export function PaymentsReceivedScreen(): React.JSX.Element {
  const router = useRouter();
  const tenant = useActiveTenant();
  const [search, setSearch] = useState("");
  const q = search.trim();
  const list = useInfiniteQuery({
    queryKey: [...workspaceKeys.moneyIn(tenant), "payments", q],
    staleTime: stale.feed,
    initialPageParam: "",
    queryFn: ({ pageParam, signal }) =>
      listPaymentsReceived({ q, cursor: pageParam || null }, { signal }),
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const rows = list.data?.pages.flatMap((page) => page.items) ?? [];
  const receive = () => router.push("/money/receipts/new" as never);

  return (
    <ScreenShell
      title="Payments received"
      scroll={false}
      bleed
      headerActions={[
        { icon: "plus", label: "Receive payment", onPress: receive },
      ]}
    >
      <View style={{ paddingHorizontal: 16, paddingBottom: 6 }}>
        <SearchField
          value={search}
          onChangeText={setSearch}
          placeholder="Search payments"
          accessibilityLabel="Search payments"
        />
      </View>
      <SalesList
        query={list}
        count={rows.length}
        noun="payments"
        filtered={q !== ""}
        icon="money-in"
        onRefresh={async () => {
          await list.refetch();
        }}
        emptyAction={
          <Button variant="secondary" onPress={receive}>
            Receive payment
          </Button>
        }
        rows={rows}
        rowId={(row) => row.payment_id}
        onPressRow={(row) =>
          row.party_id
            ? () =>
                router.push(
                  `/contacts/${encodeURIComponent(row.party_id!)}` as never,
                )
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
          value: row.status === "REVERSED" ? "Reversed" : "Recorded",
          tone: row.status === "REVERSED" ? "danger" : "neutral",
        })}
        columns={[
          {
            id: "party",
            label: "Customer",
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
          { id: "reference", label: "Reference", cell: (row) => row.reference },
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
    </ScreenShell>
  );
}
