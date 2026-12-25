import React, { useState } from "react";
import { StyleSheet, View } from "react-native";
import { useRouter } from "expo-router";
import { useQuery } from "@tanstack/react-query";
import { CardShell, DataCard, Kv, ListRow, Segmented } from "@finops/ui-native";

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
  statusTone,
  titleCase,
} from "../../lib/workbench";
import { ScreenShell } from "../../components/shell";
import { SearchPicker } from "../../components/search-picker";
import { trimZeros } from "../../lib/items";
import { movementIcon } from "../../lib/row-icons";
import { isPositive } from "../../lib/stock-moves";
import { useStockNames } from "../../lib/stock-names";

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
  const itemId = itemFilter || undefined;
  const names = useStockNames();
  const amount = (qty: string, item: string) =>
    `${trimZeros(qty)} ${names.unit(item)}`.trim();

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
      <SearchPicker
        label="Item"
        placeholder={tab === "movements" ? "Choose an item" : "All items"}
        clearLabel={tab === "movements" ? undefined : "All items"}
        value={itemFilter}
        options={names.items.map((item) => ({
          value: item.item_id,
          label: item.name,
          subtitle: item.sku,
        }))}
        onChange={setItemFilter}
      />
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
              key={`${b.item_id}-${b.warehouse_id}-${b.location_id ?? ""}`}
              icon="package"
              title={names.item(b.item_id)}
              subtitle={[
                names.warehouse(b.warehouse_id),
                names.place(b.location_id),
                isPositive(b.qty_reserved)
                  ? `${trimZeros(b.qty_reserved)} reserved`
                  : null,
              ]
                .filter(Boolean)
                .join(" · ")}
              amount={amount(b.qty_physical, b.item_id)}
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
          loading={movements.isLoading}
          error={
            movements.error ? { message: queryError(movements.error) } : null
          }
          onRetry={() => void movements.refetch()}
          empty={{
            title: itemId ? "No movements" : "Choose an item",
          }}
        >
          {(movements.data?.items ?? []).map((m) => (
            <ListRow
              key={m.movement_id}
              icon={movementIcon(m.qty_delta)}
              title={titleCase(m.kind)}
              subtitle={fmtDateTime(m.created_at)}
              amount={amount(m.qty_delta, itemFilter)}
            />
          ))}
        </DataCard>
      ) : null}
      {tab === "reservations" ? (
        <DataCard
          icon="clock"
          title="Reservations"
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
              title={names.item(r.item_id)}
              status={{ label: titleCase(r.state), tone: statusTone(r.state) }}
              amount={amount(r.qty_outstanding, r.item_id)}
            />
          ))}
        </DataCard>
      ) : null}
      {tab === "transfers" ? (
        <DataCard
          icon="arrow"
          title="Transfers"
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
              title={names.item(t.item_id)}
              subtitle={`${names.warehouse(t.from_warehouse_id)} to ${names.warehouse(t.to_warehouse_id)}`}
              status={{ label: titleCase(t.state), tone: statusTone(t.state) }}
              amount={amount(t.qty_shipped, t.item_id)}
            />
          ))}
        </DataCard>
      ) : null}
    </ScreenShell>
  );
}

const styles = StyleSheet.create({ tabs: { marginBottom: 2 } });
