import React, { useState } from "react";
import { useLocalSearchParams } from "expo-router";
import { useQuery } from "@tanstack/react-query";
import {
  CardShell,
  DataCard,
  Kv,
  ListRow,
  IconButton,
} from "@finops/ui-native";

import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  fmtDateTime,
  getInventoryItem,
  listStockBalances,
  listStockMovements,
  pick,
  titleCase,
} from "../../lib/workbench";
import { AskCopilotButton } from "../../components/ask-copilot-button";
import { ScreenShell } from "../../components/shell";
import { movementIcon } from "../../lib/row-icons";
import { ReorderRules } from "./ReorderRules";
import { StockMoves, useStockMoves } from "./StockMoves";
import { RevalueSheet } from "./RevalueSheet";
import { trimZeros, useCan } from "../../lib/items";
import { useChart } from "../../lib/pickers";
import { useStockNames } from "../../lib/stock-names";
import { isPositive } from "../../lib/stock-moves";
import { useBaseCurrency } from "../../lib/base-currency";
import { formatAmount } from "@finops/api-client";

/** `screen.inventory-item` — one stock item: its accounts/policy facts,
 * on-hand balances per warehouse, and the movement journal. */
export function InventoryItemScreen(): React.JSX.Element {
  const tenant = useActiveTenant();
  const base = useBaseCurrency();
  const { id } = useLocalSearchParams<{ id: string }>();
  const itemId = typeof id === "string" ? id : "";

  const item = useQuery({
    queryKey: [...workspaceKeys.ledger(tenant), "inv-item", itemId],
    staleTime: stale.accounts,
    enabled: itemId.length > 0,
    queryFn: ({ signal }) => getInventoryItem(itemId, { signal }),
  });
  const balances = useQuery({
    queryKey: [...workspaceKeys.ledger(tenant), "inv-item-balances", itemId],
    staleTime: stale.overview,
    enabled: itemId.length > 0,
    queryFn: ({ signal }) =>
      listStockBalances({ item_id: itemId, limit: 50 }, { signal }),
  });
  const movements = useQuery({
    queryKey: [...workspaceKeys.ledger(tenant), "inv-item-movements", itemId],
    staleTime: stale.overview,
    enabled: itemId.length > 0,
    queryFn: ({ signal }) =>
      listStockMovements({ item_id: itemId, limit: 50 }, { signal }),
  });
  const it = item.data;
  const names = useStockNames();
  const chart = useChart();
  const account = (id: string | null) => {
    const row = chart.data?.find((entry) => entry.id === id);
    if (row) return `${row.account_number} ${row.account_name}`;
    return id ? (chart.isLoading ? "…" : "Not in your accounts") : "Not set";
  };
  const moves = useStockMoves(balances.data?.items ?? []);
  const can = useCan();
  const [revaluing, setRevaluing] = useState(false);

  return (
    <ScreenShell route="/inventory" title="Item" headerActions={moves.actions}>
      <AskCopilotButton
        record={
          it
            ? {
                kind: "item",
                id: itemId,
                label: [it.sku, it.name].filter(Boolean).join(" "),
              }
            : null
        }
      />
      {it ? (
        <CardShell
          icon="package"
          title={it.name}
          subtitle={it.sku || undefined}
        >
          <Kv label="Unit" value={pick(it.base_uom)} />
          <Kv label="Stock policy" value={titleCase(it.stock_policy)} />
          <Kv label="Status" value={titleCase(it.lifecycle)} />
          <Kv label="Stock account" value={account(it.inventory_account_id)} />
          <Kv
            label="Cost of goods account"
            value={account(it.cogs_account_id)}
          />
          <Kv
            label="Adjustment account"
            value={account(it.adjustment_account_id)}
          />
        </CardShell>
      ) : null}
      <DataCard
        icon="inventory"
        title="On hand"
        loading={item.isLoading || balances.isLoading}
        error={
          item.error || balances.error
            ? { message: queryError(item.error ?? balances.error) }
            : null
        }
        onRetry={() => {
          void item.refetch();
          void balances.refetch();
        }}
        aside={
          it &&
          can("inventory.adjust") &&
          (balances.data?.items ?? []).some((b) =>
            isPositive(b.qty_physical),
          ) ? (
            <IconButton
              icon="money"
              variant="ghost"
              size={44}
              accessibilityLabel="Change stock value"
              onPress={() => setRevaluing(true)}
            />
          ) : undefined
        }
        empty={{ title: "No stock", body: "This item has no on-hand balance." }}
      >
        {(balances.data?.items ?? []).map((b) => (
          <ListRow
            key={`${b.warehouse_id}-${b.location_id ?? ""}`}
            icon="inventory"
            title={moves.warehouseName(b.warehouse_id)}
            subtitle={
              [
                names.place(b.location_id),
                isPositive(b.qty_reserved)
                  ? `${trimZeros(b.qty_reserved)} reserved`
                  : null,
              ]
                .filter(Boolean)
                .join(" · ") || undefined
            }
            amount={`${trimZeros(b.qty_physical)} ${it?.base_uom ?? ""}`.trim()}
            trailingBottom={`Value ${formatAmount(b.value, base)}`}
          />
        ))}
      </DataCard>
      {it ? <StockMoves item={it} moves={moves} /> : null}
      {it ? (
        <RevalueSheet
          item={it}
          balances={balances.data?.items ?? []}
          warehouseName={moves.warehouseName}
          open={revaluing}
          onClose={() => setRevaluing(false)}
        />
      ) : null}
      {it ? (
        <ReorderRules itemId={itemId} itemName={it.name} uom={it.base_uom} />
      ) : null}
      <DataCard
        icon="refresh"
        title="Movement journal"
        loading={movements.isLoading}
        error={
          movements.error ? { message: queryError(movements.error) } : null
        }
        onRetry={() => void movements.refetch()}
        empty={{
          title: "No movements",
          body: "Stock movements for this item appear here.",
        }}
      >
        {(movements.data?.items ?? []).map((m) => (
          <ListRow
            key={m.movement_id}
            icon={movementIcon(m.qty_delta)}
            title={titleCase(m.kind)}
            subtitle={fmtDateTime(m.created_at)}
            amount={`${trimZeros(m.qty_delta)} ${it?.base_uom ?? ""}`.trim()}
          />
        ))}
      </DataCard>
    </ScreenShell>
  );
}
