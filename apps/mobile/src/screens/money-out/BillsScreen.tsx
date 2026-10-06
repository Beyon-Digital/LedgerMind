import React, { useState } from "react";
import { useInfiniteQuery } from "@tanstack/react-query";
import { useRouter } from "expo-router";

import { Button, DataCard, Segmented } from "@finops/ui-native";

import { moneyOutReads } from "../../lib/money-out";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { ScreenShell } from "../../components/shell";
import { BillRow } from "./BillRow";

const LIFECYCLES = [
  { value: "", label: "All" },
  { value: "received", label: "Received" },
  { value: "submitted", label: "Submitted" },
  { value: "approved", label: "Approved" },
  { value: "posted", label: "Posted" },
] as const;

type LifecycleFilter = (typeof LIFECYCLES)[number]["value"];

/** Bills intake list — entry to bill-review / duplicate / approved. */
export function BillsScreen(): React.JSX.Element {
  const router = useRouter();
  const tenant = useActiveTenant();
  const [lifecycle, setLifecycle] = useState<LifecycleFilter>("");
  const bills = useInfiniteQuery({
    queryKey: [
      ...workspaceKeys.tenant(tenant),
      "money-out",
      "bills",
      lifecycle,
    ],
    staleTime: stale.feed,
    queryFn: ({ pageParam }) =>
      moneyOutReads.listBills({
        lifecycle: (lifecycle || undefined) as
          | "received"
          | "submitted"
          | "approved"
          | "rejected"
          | "posted"
          | "cancelled"
          | "duplicate"
          | undefined,
        cursor: pageParam || undefined,
        limit: 50,
      }),
    initialPageParam: "",
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const items = bills.data?.pages.flatMap((page) => page.items) ?? [];

  return (
    <ScreenShell title="Bills">
      <Button
        icon="plus"
        onPress={() => router.push("/money/documents/new" as never)}
        block
      >
        Add a bill document
      </Button>
      <Segmented
        options={LIFECYCLES.map((entry) => ({
          value: entry.value,
          label: entry.label,
        }))}
        value={lifecycle}
        onChange={setLifecycle}
      />
      <DataCard
        title="Registered bills"
        subtitle={`${items.length} shown`}
        loading={bills.isLoading}
        error={bills.error ? { message: queryError(bills.error) } : null}
        onRetry={() => void bills.refetch()}
        empty={{
          title: "No bills here yet",
          body: "Upload a supplier bill document — the bill registers after you check the details.",
        }}
        footer={
          bills.hasNextPage ? (
            <Button
              variant="ghost"
              size="sm"
              onPress={() => void bills.fetchNextPage()}
              loading={bills.isFetchingNextPage}
            >
              Load more bills
            </Button>
          ) : undefined
        }
      >
        {items.map((bill) => (
          <BillRow
            key={bill.bill_id}
            bill={bill}
            onPress={() =>
              router.push(
                (bill.duplicate_state === "SUSPECT"
                  ? `/money/bills/${bill.bill_id}/duplicate`
                  : bill.lifecycle === "POSTED"
                    ? `/money/bills/${bill.bill_id}/approved`
                    : `/money/bills/${bill.bill_id}`) as never,
              )
            }
          />
        ))}
      </DataCard>
    </ScreenShell>
  );
}
