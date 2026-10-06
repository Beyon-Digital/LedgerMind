//! `screen.incoming` — the "Money coming in" workspace (native). KPI strip
//! from `reporting/money_snapshot`, the list from `receivables/list_open_items`
//! + `reporting/ar_aging` residuals.

import React, { useMemo, useState } from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";
import { useQuery } from "@tanstack/react-query";
import {
  Button,
  DataCard,
  ListRow,
  MetricCard,
  NText,
  Segmented,
  useTheme,
} from "@finops/ui-native";

import { usePrimaryBook } from "../../lib/finance";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { ScreenShell } from "../../components/shell";
import {
  arAging,
  getMoneySnapshot,
  listCommercialContacts,
  listOpenItems,
  type AgingRow,
  type OpenItem,
} from "./api";
import {
  currencySymbol,
  isPartPaid,
  isZeroMoney,
  openItemBadge,
} from "./model";
import { Money, partyName } from "./shared";

type Segment = "open" | "part" | "settled";

const SEGMENTS: { value: Segment; label: string }[] = [
  { value: "open", label: "Open" },
  { value: "part", label: "Part paid" },
  { value: "settled", label: "Settled" },
];

export function IncomingScreen(): React.JSX.Element {
  const router = useRouter();
  const tenant = useActiveTenant();
  const [segment, setSegment] = useState<Segment>("open");
  const [search, setSearch] = useState("");
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const { colors } = useTheme();

  const contactsQuery = useQuery({
    queryKey: workspaceKeys.moneyCustomers(tenant),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listCommercialContacts("CUSTOMER", { signal }),
  });

  const snapshotQuery = useQuery({
    queryKey: [...workspaceKeys.moneyIncoming(bookId, tenant), "snapshot"],
    staleTime: stale.overview,
    enabled: bookId != null,
    queryFn: ({ signal }) => getMoneySnapshot(bookId, null, { signal }),
  });

  const itemsQuery = useQuery({
    queryKey: workspaceKeys.moneyOpenItems(null, tenant),
    staleTime: stale.feed,
    queryFn: ({ signal }) => listOpenItems({ lifecycle: null }, { signal }),
  });

  const agingQuery = useQuery({
    queryKey: [...workspaceKeys.moneyIncoming(bookId, tenant), "aging"],
    staleTime: stale.feed,
    enabled: bookId != null,
    queryFn: ({ signal }) => arAging({ book_id: bookId }, { signal }),
  });
  const agingByItem = useMemo(() => {
    const map = new Map<string, AgingRow>();
    for (const row of agingQuery.data?.rows ?? [])
      map.set(row.open_item_id, row);
    return map;
  }, [agingQuery.data]);

  const items = (itemsQuery.data ?? [])
    .filter((item) => {
      if (segment === "open")
        return item.lifecycle === "OPEN" && !isPartPaid(item);
      if (segment === "part") return isPartPaid(item);
      return item.lifecycle === "SETTLED";
    })
    .filter((item) => {
      if (!search.trim()) return true;
      const name = partyName(contactsQuery.data, item.party_id);
      return `${name} ${item.document_number}`
        .toLowerCase()
        .includes(search.trim().toLowerCase());
    });

  const figures = snapshotQuery.data?.figures ?? [];
  const outstanding = figures.filter((f) => f.key === "ar_outstanding");
  const overdue = figures.filter((f) => f.key === "ar_overdue");

  return (
    <ScreenShell title="Money coming in">
      <View style={{ flexDirection: "row", gap: 10 }}>
        <Button
          variant="secondary"
          icon="receipt"
          style={{ flex: 1 }}
          onPress={() => router.push("/money/receipts/new" as never)}
        >
          Record receipt
        </Button>
        <Button
          icon="plus"
          style={{ flex: 1 }}
          onPress={() => router.push("/money/invoices/new" as never)}
        >
          New invoice
        </Button>
      </View>

      {snapshotQuery.isError ? (
        <NText variant="small" color={colors.textSecondary}>
          Receivables snapshot unavailable — {queryError(snapshotQuery.error)}
        </NText>
      ) : (
        <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 10 }}>
          {(outstanding.length ? outstanding : [null]).map((f, i) => (
            <MetricCard
              key={`out-${f?.currency ?? i}`}
              style={{ flexGrow: 1, minWidth: 150 }}
              label={f ? `Outstanding · ${f.currency}` : "Outstanding"}
              value={`${currencySymbol(f?.currency)}${f?.amount ?? "0.0000"}`}
              footer="Across open invoices"
              tone="accent"
              loading={snapshotQuery.isLoading || book.isLoading}
            />
          ))}
          {(overdue.length ? overdue : [null]).map((f, i) => (
            <MetricCard
              key={`due-${f?.currency ?? i}`}
              style={{ flexGrow: 1, minWidth: 150 }}
              label={f ? `Overdue · ${f.currency}` : "Overdue"}
              value={`${currencySymbol(f?.currency)}${f?.amount ?? "0.0000"}`}
              footer="Past due date"
              loading={snapshotQuery.isLoading || book.isLoading}
            />
          ))}
        </View>
      )}

      <Segmented
        options={SEGMENTS}
        value={segment}
        onChange={(v) => setSegment(v)}
      />

      <DataCard
        title="Receivables"
        subtitle={`${items.length} invoices`}
        filter={{
          search,
          onSearchChange: setSearch,
          searchPlaceholder: "Search customer or invoice…",
        }}
        loading={itemsQuery.isLoading}
        error={
          itemsQuery.error ? { message: queryError(itemsQuery.error) } : null
        }
        onRetry={() => void itemsQuery.refetch()}
        empty={{
          title: segment === "settled" ? "Nothing settled yet" : "Nothing owed",
          body:
            segment === "open"
              ? "Issue an invoice and it lands here the moment the customer owes you."
              : segment === "part"
                ? "Invoices with a partial payment show up here."
                : "Paid invoices appear here for the record.",
        }}
      >
        {items.map((item: OpenItem) => {
          const badge = openItemBadge(item);
          const aging = agingByItem.get(item.open_item_id);
          const remaining = item.open_amount;
          return (
            <ListRow
              key={item.open_item_id}
              icon="receipt"
              title={`${item.document_number} · ${partyName(contactsQuery.data, item.party_id)}`}
              subtitle={
                aging
                  ? `Due ${shortDate(item.due_date)} · ${aging.bucket_label}`
                  : `Due ${shortDate(item.due_date)}`
              }
              status={{ label: badge.label, tone: badge.tone }}
              trailingTop={
                <Money
                  amount={remaining}
                  currency={item.currency}
                  variant="smallMedium"
                />
              }
              trailingBottom={
                !isZeroMoney(item.allocated_total) &&
                !isZeroMoney(remaining) ? (
                  <Money
                    amount={item.allocated_total}
                    currency={item.currency}
                    variant="caption"
                    color={colors.textTertiary}
                  />
                ) : undefined
              }
              onPress={() =>
                router.push(`/money/invoices/${item.origin_header_id}` as never)
              }
            />
          );
        })}
      </DataCard>

      {agingQuery.isError ? (
        <NText variant="caption" color={colors.textTertiary}>
          Aging buckets unavailable — {queryError(agingQuery.error)}
        </NText>
      ) : null}
    </ScreenShell>
  );
}
