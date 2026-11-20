//! `screen.inventory-item` (expert-workbench) — one catalog item: facts,
//! on-hand balances per warehouse, and its movement journal.

import { useQuery } from "@tanstack/react-query";

import { Badge, Button, CardShell } from "@finops/ui";
import { useCopilotRecord } from "../../app/copilot-context";
import { stale, workspaceKeys } from "../../lib/query";
import { navigate } from "../../lib/router";
import { listBookAccounts, usePrimaryBook } from "../../lib/finance";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  FactGrid,
  TableCard,
  Workbench,
  displayMoney,
  fmtDate,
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
import { WAREHOUSE_LABEL } from "./items";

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
  // Account names for the item's ledger accounts (never show their ids).
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const accounts = useQuery({
    queryKey: [...workspaceKeys.accounts(tenant, bookId ?? undefined), "inventory-item-names"],
    staleTime: stale.accounts,
    enabled: bookId != null,
    queryFn: ({ signal }) => listBookAccounts(bookId as string, { signal }),
  });
  const accountName = (accountId: string | null): string => {
    if (!accountId) return "—";
    const found = accounts.data?.find((a) => a.id === accountId);
    return found ? `${found.account_number} ${found.account_name}` : "—";
  };
  const i = item.data;
  // Copilot can be asked about this item once it has loaded (requirement 7.3).
  useCopilotRecord(i ? { kind: "item", id, label: `${i.sku} ${i.name}` } : null);
  return (
    <Workbench
      title={i ? `${i.sku} — ${i.name}` : "Inventory item"}
      subtitle={i ? i.name : "Loading item…"}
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
              { label: "Inventory account", value: accountName(i.inventory_account_id) },
              { label: "COGS account", value: accountName(i.cogs_account_id) },
              { label: "Adjustment account", value: accountName(i.adjustment_account_id) },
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
          { label: "Warehouse", width: "130px", render: () => WAREHOUSE_LABEL },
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
          { label: "Date", width: "110px", render: (m) => fmtDate(m.accounting_date) },
          { label: "Kind", width: "130px", render: (m) => titleCase(m.kind) },
          { label: "Warehouse", width: "110px", render: () => WAREHOUSE_LABEL },
          { label: "Qty change", width: "100px", align: "right", render: (m) => m.qty_delta },
          { label: "Qty after", width: "100px", align: "right", render: (m) => m.qty_after },
          {
            label: "Value change",
            width: "130px",
            align: "right",
            render: (m) => displayMoney(m.value_delta),
          },
        ]}
        rows={movements.data?.items ?? []}
        getKey={(m) => m.movement_id}
      />
    </Workbench>
  );
}
