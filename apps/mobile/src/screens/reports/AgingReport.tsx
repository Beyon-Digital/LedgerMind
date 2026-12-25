//! What is owed, by how late it is: the server's total for each currency and
//! age, then every open document, the latest first.

import React from "react";
import { View } from "react-native";
import { useInfiniteQuery, useQuery } from "@tanstack/react-query";
import { useRouter } from "expo-router";
import { formatMoney } from "@finops/api-client";
import {
  CardShell,
  DataCard,
  Kv,
  PaginationLoadMore,
  RecordTable,
  type RecordColumn,
} from "@finops/ui-native";

import { today } from "../../components/command-sheet";
import {
  getAging,
  type AgingRow,
  type ReportSide,
} from "../../lib/open-reports";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { listCommercialContacts } from "../money/api";
import { partyName } from "../money/shared";
import { useReportFile, type OfferFile } from "./ShareReport";

const lateness = (days: number): string =>
  days <= 0 ? "Not due" : days === 1 ? "1 day late" : `${days} days late`;

export function AgingReport({
  side,
  offer,
}: {
  side: ReportSide;
  offer: OfferFile;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const router = useRouter();
  const asOf = today();
  const aging = useInfiniteQuery({
    queryKey: [...workspaceKeys.reports(tenant), "aging", side, asOf],
    staleTime: stale.reports,
    initialPageParam: "",
    queryFn: ({ pageParam, signal }) =>
      getAging(side, { asOf, cursor: pageParam || null }, { signal }),
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const contacts = useQuery({
    queryKey: [...workspaceKeys.contacts(tenant), "report", side],
    staleTime: stale.accounts,
    queryFn: ({ signal }) =>
      listCommercialContacts(side === "AR" ? "CUSTOMER" : "VENDOR", { signal }),
  });
  const first = aging.data?.pages[0];
  const rows = aging.data?.pages.flatMap((page) => page.rows) ?? [];
  useReportFile(
    offer,
    rows.length > 0
      ? { report: side === "AR" ? "ar_aging" : "ap_aging", as_of: asOf }
      : null,
  );
  const columns: RecordColumn<AgingRow>[] = [
    {
      id: "party",
      label: side === "AR" ? "Customer" : "Vendor",
      cell: (row) => partyName(contacts.data, row.party_id),
      flex: 2,
    },
    { id: "number", label: "Number", cell: (row) => row.document_number },
    {
      id: "due",
      label: "Due",
      cell: (row) => `Due ${shortDate(row.due_date)}`,
    },
    { id: "late", label: "Age", cell: (row) => lateness(row.days_overdue) },
    {
      id: "owed",
      label: "Owed",
      numeric: true,
      cell: (row) => formatMoney(row.residual_as_of, row.currency),
    },
  ];
  return (
    <View style={{ gap: 14 }}>
      {(first?.totals ?? []).map((total) => (
        <CardShell
          key={total.currency}
          icon={side === "AR" ? "money-in" : "money-out"}
          title={formatMoney(total.total, total.currency)}
          subtitle={`${total.item_count} open`}
        >
          {total.bucket_totals.map((amount, index) => (
            <Kv
              key={first?.bucket_labels[index] ?? index}
              label={first?.bucket_labels[index] ?? ""}
              value={formatMoney(amount, total.currency)}
            />
          ))}
        </CardShell>
      ))}
      <DataCard
        icon="document"
        title={side === "AR" ? "Unpaid invoices" : "Unpaid bills"}
        loading={aging.isLoading}
        error={
          aging.error && rows.length === 0
            ? { message: queryError(aging.error) }
            : null
        }
        onRetry={() => void aging.refetch()}
        empty={{ title: "Nothing is owed" }}
        footer={
          aging.hasNextPage ? (
            <PaginationLoadMore
              hasMore
              label="Show more"
              pending={aging.isFetchingNextPage}
              onLoadMore={() => void aging.fetchNextPage()}
            />
          ) : undefined
        }
      >
        {/* An empty list, not a null, is what the card reads as empty. */}
        {rows.length > 0
          ? [
              <RecordTable
                key="rows"
                accessibilityLabel={
                  side === "AR" ? "Unpaid invoices" : "Unpaid bills"
                }
                columns={columns}
                rows={rows}
                rowId={(row) => row.open_item_id}
                onPressRow={
                  side === "AR"
                    ? (row) =>
                        router.push(
                          `/money/receipts/new?openItemId=${row.open_item_id}` as never,
                        )
                    : undefined
                }
              />,
            ]
          : []}
      </DataCard>
    </View>
  );
}
