import React, { useState } from "react";
import { StyleSheet, View } from "react-native";
import { useRouter } from "expo-router";
import { useQuery } from "@tanstack/react-query";
import {
  CardShell,
  DataCard,
  Kv,
  ListRow,
  NText,
  Segmented,
} from "@finops/ui-native";

import { usePrimaryBook } from "../../lib/finance";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  fmtDateTime,
  getActiveCostingPolicy,
  listReservations,
  listStockBalances,
  listStockMovements,
  listTransfers,
  money,
  pick,
  shortId,
  statusTone,
  titleCase,
} from "../../lib/workbench";
import { ScreenShell } from "../../components/shell";
import { movementIcon } from "../../lib/row-icons";

type Tab = "balances" | "movements" | "reservations" | "transfers";

/** `screen.inventory` — "Stock and costs": balances (tap → item detail),
 * the movement journal (item-scoped on the wire), reservations and
 * transfers, plus the active costing policy card. */
export function InventoryScreen(): React.JSX.Element {
  const router = useRouter();
  const tenant = useActiveTenant();
  const [tab, setTab] = useState<Tab>("balances");
  const [itemFilter, setItemFilter] = useState("");
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const itemId = itemFilter.trim() || undefined;

  const costing = useQuery({
    queryKey: [...workspaceKeys.ledger(tenant), "inv-costing", bookId],
    staleTime: stale.accounts,
    enabled: bookId != null,
    queryFn: ({ signal }) =>
      getActiveCostingPolicy(bookId as string, undefined, { signal }),
  });
  const balances = useQuery({
    queryKey: [...workspaceKeys.ledger(tenant), "inv-balances", itemId],
    staleTime: stale.overview,
    enabled: tab === "balances",
    queryFn: ({ signal }) =>
      listStockBalances({ item_id: itemId, limit: 100 }, { signal }),
  });
  const movements = useQuery({
    queryKey: [...workspaceKeys.ledger(tenant), "inv-movements", itemId],
    staleTime: stale.overview,
    enabled: tab === "movements" && itemId != null,
    queryFn: ({ signal }) =>
      listStockMovements({ item_id: itemId, limit: 100 }, { signal }),
  });
  const reservations = useQuery({
    queryKey: [...workspaceKeys.ledger(tenant), "inv-reservations", itemId],
    staleTime: stale.overview,
    enabled: tab === "reservations",
    queryFn: ({ signal }) =>
      listReservations({ item_id: itemId, limit: 100 }, { signal }),
  });
  const transfers = useQuery({
    queryKey: [...workspaceKeys.ledger(tenant), "inv-transfers", itemId],
    staleTime: stale.overview,
    enabled: tab === "transfers",
    queryFn: ({ signal }) =>
      listTransfers({ item_id: itemId, limit: 100 }, { signal }),
  });
  const policy = costing.data ?? null;

  return (
    <ScreenShell
      route="/inventory"
      title="Stock"
      headerActions={[
        {
          icon: "clock",
          label: "Turnaround",
          onPress: () => router.push("/inventory/turnaround" as never),
        },
        {
          icon: "workspace",
          label: "Warehouses",
          onPress: () => router.push("/inventory/warehouses" as never),
        },
      ]}
    >
      <View style={styles.tabs}>
        <Segmented<Tab>
          value={tab}
          onChange={setTab}
          options={[
            { value: "balances", label: "Balances", icon: "package" },
            { value: "movements", label: "Movements", icon: "refresh" },
            { value: "reservations", label: "Reservations", icon: "clock" },
            { value: "transfers", label: "Transfers", icon: "arrow" },
          ]}
        />
      </View>
      {policy ? (
        <CardShell
          icon="settings"
          title="Costing policy"
          subtitle="Active for the primary book"
        >
          <Kv label="Method" value={titleCase(policy.method)} />
          <Kv label="Status" value={policy.is_active ? "Active" : "Inactive"} />
        </CardShell>
      ) : null}
      {tab === "balances" ? (
        <DataCard
          icon="package"
          title="On hand"
          subtitle="Physical vs reserved stock per item and warehouse."
          filter={{
            search: itemFilter,
            onSearchChange: setItemFilter,
            searchPlaceholder: "Filter by item id…",
          }}
          loading={balances.isLoading}
          error={
            balances.error ? { message: queryError(balances.error) } : null
          }
          onRetry={() => void balances.refetch()}
          empty={{
            title: "No stock yet",
            body: "Received items show balances here.",
          }}
        >
          {(balances.data?.items ?? []).map((b) => (
            <ListRow
              key={`${b.item_id}-${b.warehouse_id}`}
              icon="package"
              title={shortId(b.item_id)}
              subtitle={`${shortId(b.warehouse_id)} · reserved ${money(b.qty_reserved)}`}
              amount={b.qty_physical}
              onPress={() =>
                router.push(`/inventory/items/${b.item_id}` as never)
              }
            />
          ))}
        </DataCard>
      ) : null}
      {tab === "movements" ? (
        <DataCard
          icon="refresh"
          title="Movement journal"
          subtitle="Movements are item-scoped — enter an item id to read the journal."
          filter={{
            search: itemFilter,
            onSearchChange: setItemFilter,
            searchPlaceholder: "Item id…",
          }}
          loading={movements.isLoading}
          error={
            movements.error ? { message: queryError(movements.error) } : null
          }
          onRetry={() => void movements.refetch()}
          empty={{
            title: itemId ? "No movements" : "Item id needed",
            body: itemId
              ? "This item has no stock movements."
              : "The movement read is scoped to an item — filter by an item id above.",
          }}
        >
          {(movements.data?.items ?? []).map((m) => (
            <ListRow
              key={m.movement_id}
              icon={movementIcon(m.qty_delta)}
              title={titleCase(m.kind)}
              subtitle={`${fmtDateTime(m.created_at)} · seq ${m.seq}`}
              amount={m.qty_delta}
            />
          ))}
        </DataCard>
      ) : null}
      {tab === "reservations" ? (
        <DataCard
          icon="clock"
          title="Reservations"
          filter={{
            search: itemFilter,
            onSearchChange: setItemFilter,
            searchPlaceholder: "Filter by item id…",
          }}
          loading={reservations.isLoading}
          error={
            reservations.error
              ? { message: queryError(reservations.error) }
              : null
          }
          onRetry={() => void reservations.refetch()}
          empty={{
            title: "No reservations",
            body: "Open stock reservations appear here.",
          }}
        >
          {(reservations.data?.items ?? []).map((r) => (
            <ListRow
              key={r.reservation_id}
              icon="clock"
              title={shortId(r.item_id)}
              subtitle={`${shortId(r.reservation_id)} · ${pick(r.source_document_id)}`}
              status={{ label: titleCase(r.state), tone: statusTone(r.state) }}
              amount={r.qty_outstanding}
            />
          ))}
        </DataCard>
      ) : null}
      {tab === "transfers" ? (
        <DataCard
          icon="arrow"
          title="Transfers"
          filter={{
            search: itemFilter,
            onSearchChange: setItemFilter,
            searchPlaceholder: "Filter by item id…",
          }}
          loading={transfers.isLoading}
          error={
            transfers.error ? { message: queryError(transfers.error) } : null
          }
          onRetry={() => void transfers.refetch()}
          empty={{
            title: "No transfers",
            body: "Warehouse transfers appear here.",
          }}
        >
          {(transfers.data?.items ?? []).map((t) => (
            <ListRow
              key={t.transfer_id}
              icon="arrow"
              title={`${shortId(t.from_warehouse_id)} → ${shortId(t.to_warehouse_id)}`}
              subtitle={shortId(t.item_id)}
              status={{ label: titleCase(t.state), tone: statusTone(t.state) }}
              amount={t.qty_shipped}
            />
          ))}
        </DataCard>
      ) : null}
      <NText variant="small" color="tertiary" style={{ marginTop: 4 }}>
        Stock counts and values come straight from the ledger — nothing is
        computed on device.
      </NText>
    </ScreenShell>
  );
}

const styles = StyleSheet.create({ tabs: { marginBottom: 2 } });
