//! `screen.inventory-item` (expert-workbench) — one catalog item: facts,
//! on-hand balances per warehouse, and its movement journal.

import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  ArrowLeftRight,
  Calculator,
  ClipboardCheck,
  PackagePlus,
  PackageX,
} from "@finops/ui/icons";

import { Badge, CardShell } from "@finops/ui";
import { useCopilotRecord } from "../../app/copilot-context";
import { HeaderAction, HeaderOverflow } from "../../app/HeaderAction";
import { stale, workspaceKeys } from "../../lib/query";
import { listBookAccounts, usePrimaryBook } from "../../lib/finance";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  FactGrid,
  TableCard,
  Workbench,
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
import { sign, parseDec } from "./decimal";
import { CountStockDialog } from "./CountStockDialog";
import { MoveStockDialog } from "./MoveStockDialog";
import { MovementKind } from "./MovementKind";
import { MovementNotice } from "./MovementParts";
import { ReceiveStockDialog } from "./ReceiveStockDialog";
import { ReorderRules } from "./ReorderRules";
import { RevalueDialog, WriteOffDialog } from "./AdjustValueDialogs";
import { TransfersInTransit } from "./TransfersInTransit";
import { useWarehouseNames, warehouseName } from "./warehouses";
import { useBaseCurrency } from "../../lib/base-currency";
import { formatAmount } from "@finops/api-client";

type StockDialogKind = "receive" | "count" | "write-off" | "revalue" | "move";

export function InventoryItemPage({ id }: { id: string }): React.JSX.Element {
  const tenant = useActiveTenant();
  const base = useBaseCurrency();
  const warehouses = useWarehouseNames();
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
  const [dialog, setDialog] = useState<StockDialogKind | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const movement = i
    ? { item_id: i.item_id, sku: i.sku, name: i.name, base_uom: i.base_uom }
    : null;
  const adjustmentFound = i?.adjustment_account_id
    ? accounts.data?.find((a) => a.id === i.adjustment_account_id)
    : undefined;
  const adjustmentFallback = adjustmentFound
    ? {
        account_id: adjustmentFound.id,
        account_number: adjustmentFound.account_number,
        account_name: adjustmentFound.account_name,
      }
    : null;
  // Stock can only leave, move or be revalued where there is some.
  const stocked = (balances.data?.items ?? []).filter((b) => {
    const qty = parseDec(b.qty_physical, 12);
    return qty != null && sign(qty) > 0;
  });
  const holdsStock = stocked.length > 0;
  const onlyWarehouse =
    stocked.length > 0 && stocked.every((b) => b.warehouse_id === stocked[0]?.warehouse_id)
      ? (stocked[0]?.warehouse_id ?? null)
      : null;
  const close = (open: boolean) => {
    if (!open) setDialog(null);
  };
  return (
    <Workbench
      title={i ? `${i.sku} — ${i.name}` : "Inventory item"}
      actions={
        movement ? (
          <>
            <HeaderOverflow
              actions={[
                { icon: ClipboardCheck, label: "Count stock", onClick: () => setDialog("count") },
                ...(holdsStock
                  ? [
                      {
                        icon: ArrowLeftRight,
                        label: "Move stock",
                        onClick: () => setDialog("move"),
                      },
                      { icon: Calculator, label: "Revalue", onClick: () => setDialog("revalue") },
                      {
                        icon: PackageX,
                        label: "Write off",
                        danger: true,
                        onClick: () => setDialog("write-off"),
                      },
                    ]
                  : []),
              ]}
            />
            <HeaderAction
              icon={PackagePlus}
              label="Receive stock"
              primary
              onClick={() => setDialog("receive")}
            />
          </>
        ) : null
      }
    >
      {notice ? <MovementNotice message={notice} onDismiss={() => setNotice(null)} /> : null}
      {i ? (
        <CardShell icon="package" title="Item">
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
        icon="inventory"
        title="On hand"
        loading={item.isLoading || balances.isLoading}
        error={item.error || balances.error ? queryError(item.error ?? balances.error) : null}
        onRetry={() => {
          void item.refetch();
          void balances.refetch();
        }}
        emptyTitle="No stock"
        columns={[
          {
            label: "Warehouse",
            width: "130px",
            render: (b) => warehouseName(warehouses, b.warehouse_id),
          },
          { label: "Physical", width: "110px", align: "right", render: (b) => b.qty_physical },
          { label: "Reserved", width: "110px", align: "right", render: (b) => b.qty_reserved },
          {
            label: "Unit cost",
            width: "120px",
            align: "right",
            render: (b) => formatAmount(b.unit_cost, base),
          },
          {
            label: "Value",
            width: "140px",
            align: "right",
            render: (b) => formatAmount(b.value, base),
          },
        ]}
        rows={balances.data?.items ?? []}
        getKey={(b) => `${b.warehouse_id}-${b.location_id ?? "x"}`}
      />
      {i ? (
        <ReorderRules item={{ item_id: i.item_id, name: i.name, base_uom: i.base_uom }} />
      ) : null}
      <TransfersInTransit itemId={id} onDone={setNotice} />
      <TableCard<StockMovementRow>
        icon="clock"
        title="Movement journal"
        loading={movements.isLoading}
        error={movements.error ? queryError(movements.error) : null}
        onRetry={() => void movements.refetch()}
        emptyTitle="No movements"
        columns={[
          { label: "Date", width: "110px", render: (m) => fmtDate(m.accounting_date) },
          { label: "Kind", width: "190px", render: (m) => <MovementKind kind={m.kind} /> },
          {
            label: "Warehouse",
            width: "110px",
            render: (m) => warehouseName(warehouses, m.warehouse_id),
          },
          { label: "Qty change", width: "100px", align: "right", render: (m) => m.qty_delta },
          { label: "Qty after", width: "100px", align: "right", render: (m) => m.qty_after },
          {
            label: "Value change",
            width: "130px",
            align: "right",
            render: (m) => formatAmount(m.value_delta, base),
          },
        ]}
        rows={movements.data?.items ?? []}
        getKey={(m) => m.movement_id}
      />
      {movement && dialog === "receive" ? (
        <ReceiveStockDialog item={movement} onOpenChange={close} onDone={setNotice} />
      ) : null}
      {movement && dialog === "count" ? (
        <CountStockDialog
          item={movement}
          adjustmentFallback={adjustmentFallback}
          initialWarehouseId={onlyWarehouse}
          onOpenChange={close}
          onDone={setNotice}
        />
      ) : null}
      {movement && dialog === "write-off" ? (
        <WriteOffDialog
          item={movement}
          adjustmentFallback={adjustmentFallback}
          initialWarehouseId={onlyWarehouse}
          onOpenChange={close}
          onDone={setNotice}
        />
      ) : null}
      {movement && dialog === "revalue" ? (
        <RevalueDialog
          item={movement}
          adjustmentFallback={adjustmentFallback}
          initialWarehouseId={onlyWarehouse}
          onOpenChange={close}
          onDone={setNotice}
        />
      ) : null}
      {movement && dialog === "move" ? (
        <MoveStockDialog
          item={movement}
          initialWarehouseId={onlyWarehouse}
          onOpenChange={close}
          onDone={setNotice}
        />
      ) : null}
    </Workbench>
  );
}
