//! Purchases → Payments made (`settlements/list_payments`). A row opens the
//! contact the money moved with.

import React, { useState } from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";
import { useInfiniteQuery } from "@tanstack/react-query";
import { formatMoney } from "@finops/api-client";
import {
  Button,
  EmptyState,
  ErrorState,
  NativeButton,
  NativeHost,
  NativeList,
  NativeRow,
  SearchField,
} from "@finops/ui-native";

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
        <NativeHost>
          <NativeList
            onRefresh={async () => {
              await list.refetch();
            }}
          >
            {rows.map((row) => (
              <NativeRow
                key={row.payment_id}
                title={row.party_name ?? "No contact"}
                subtitle={[
                  shortDate(row.payment_date),
                  row.method ? words(row.method) : null,
                  row.reference,
                ]
                  .filter(Boolean)
                  .join(" · ")}
                amount={formatMoney(row.amount, row.currency)}
                value={row.status === "REVERSED" ? "Reversed" : undefined}
                tone={row.status === "REVERSED" ? "danger" : "neutral"}
                onPress={
                  row.party_id
                    ? () => router.push(`/contacts/${row.party_id}` as never)
                    : undefined
                }
              />
            ))}
            {list.hasNextPage ? (
              <NativeButton
                variant="plain"
                label={
                  list.isError ? "Couldn’t load more. Try again" : "Show more"
                }
                disabled={list.isFetchingNextPage}
                onPress={() => void list.fetchNextPage()}
              />
            ) : null}
          </NativeList>
        </NativeHost>
      )}
    </ScreenShell>
  );
}
