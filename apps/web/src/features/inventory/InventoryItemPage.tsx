//! `screen.inventory-item` (expert-workbench) — one catalog item: facts,
//! on-hand balances per warehouse, and its movement journal.

import { useQuery } from "@tanstack/react-query";

import { Badge, Button, CardShell } from "@finops/ui";
import { stale, workspaceKeys } from "../../lib/query";
import { navigate } from "../../lib/router";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  FactGrid,
  TableCard,
  Workbench,
  displayMoney,
  fmtDate,
  shortId,
  statusTone,
  titleCase,
} from "../workbench/Workbench";
import {
  getInventoryItem,
  listStockBalances,
  listStockMovements,
  type StockBalanceRow,
  type StockMovementRow,
} from "../../lib/workbench";

export function InventoryItemPage({ id }: { id: string }): React.JSX.Element {
  const tenant = useActiveTenant();
  const item = useQuery({
    queryKey: [...workspaceKeys.ledger(tenant), "inv-item", id],
    staleTime: stale.accounts,
    queryFn: ({ signal }) => getInventoryItem(id, { signal }),
  });
  const balances = useQuery({
    queryKey: [...workspaceKeys.ledger(tenant), "inv-item-balances", id],
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listStockBalances({ item_id: id, limit: 100 }, { signal }),
  });
  const movements = useQuery({
    queryKey: [...workspaceKeys.ledger(tenant), "inv-item-movements", id],
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listStockMovements({ item_id: id, limit: 200 }, { signal }),
  });
  const i = item.data;
  return (
    <Workbench
      title={i ? `${i.sku} — ${i.name}` : "Inventory item"}
      subtitle={i ? `Item ${shortId(i.item_id)}` : "Loading item…"}
      actions={
        <Button variant="ghost" onClick={() => navigate("/app/tools/inventory")}>
          ← Inventory
        </Button>
      }
    >
      {i ? (
        <CardShell title="Item">
          <FactGrid
            facts={[
              { label: "SKU", value: i.sku },
              { label: "Name", value: i.name },
              { label: "Base UoM", value: i.base_uom },
              { label: "Stock policy", value: titleCase(i.stock_policy) },
              {
                label: "Lifecycle",
                value: <Badge tone={statusTone(i.lifecycle)}>{titleCase(i.lifecycle)}</Badge>,
              },
              { label: "Inventory account", value: shortId(i.inventory_account_id) },
              { label: "COGS account", value: shortId(i.cogs_account_id) },
              { label: "Adjustment account", value: shortId(i.adjustment_account_id) },
            ]}
          />
        </CardShell>
      ) : null}
      <TableCard<StockBalanceRow>
        title="On hand"
        loading={item.isLoading || balances.isLoading}
        error={item.error || balances.error ? queryError(item.error ?? balances.error) : null}
        onRetry={() => {
          void item.refetch();
          void balances.refetch();
        }}
        emptyTitle="No stock"
        emptyBody="This item has no recorded stock balances."
        columns={[
          { label: "Warehouse", width: "130px", render: (b) => shortId(b.warehouse_id) },
          { label: "Location", width: "110px", render: (b) => shortId(b.location_id) },
          { label: "Physical", width: "110px", align: "right", render: (b) => b.qty_physical },
          { label: "Reserved", width: "110px", align: "right", render: (b) => b.qty_reserved },
          {
            label: "Unit cost",
            width: "120px",
            align: "right",
            render: (b) => displayMoney(b.unit_cost),
          },
          {
            label: "Value",
            width: "140px",
            align: "right",
            render: (b) => displayMoney(b.value),
          },
        ]}
        rows={balances.data?.items ?? []}
        getKey={(b) => `${b.warehouse_id}-${b.location_id ?? "x"}`}
      />
      <TableCard<StockMovementRow>
        title="Movement journal"
        loading={movements.isLoading}
        error={movements.error ? queryError(movements.error) : null}
        onRetry={() => void movements.refetch()}
        emptyTitle="No movements"
        emptyBody="This item has no recorded stock movements."
        columns={[
          { label: "Seq", width: "60px", align: "right", render: (m) => String(m.seq) },
          { label: "Kind", width: "130px", render: (m) => titleCase(m.kind) },
          { label: "Qty Δ", width: "100px", align: "right", render: (m) => m.qty_delta },
          { label: "Qty after", width: "100px", align: "right", render: (m) => m.qty_after },
          {
            label: "Value Δ",
            width: "120px",
            align: "right",
            render: (m) => displayMoney(m.value_delta),
          },
          { label: "Date", width: "110px", render: (m) => fmtDate(m.accounting_date) },
          { label: "Journal", width: "90px", render: (m) => shortId(m.journal_id) },
        ]}
        rows={movements.data?.items ?? []}
        getKey={(m) => m.movement_id}
      />
    </Workbench>
  );
}
