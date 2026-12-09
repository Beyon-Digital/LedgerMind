//! `screen.inventory` (expert-workbench) — "Stock and costs": the item list,
//! stock balances with the item-level movement journal, reservations,
//! transfers, and the active costing policy for the scoped book. Movements
//! are item-scoped on the wire (`item_id` required), so a person picks the
//! item by name; no screen here asks for or shows an id.

import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { ArrowLeftRight, Gauge, PackagePlus, Warehouse } from "@finops/ui/icons";

import { Badge, Select } from "@finops/ui";
import {
  ChoiceTiles,
  Disclosure,
  EmptyState,
  EntityPicker,
  Field,
  type ChoiceOption,
} from "@finops/ui/primitives";
import { HeaderAction, HeaderOverflow } from "../../app/HeaderAction";
import { stale, workspaceKeys } from "../../lib/query";
import { navigate } from "../../lib/router";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  BookScopeSelect,
  FactGrid,
  TableCard,
  Workbench,
  fmtDate,
  statusTone,
  titleCase,
  useBookScope,
} from "../workbench/Workbench";
import {
  getActiveCostingPolicy,
  listReservations,
  listStockBalances,
  listStockMovements,
  listTransfers,
  type CostingPolicyRow,
  type ReservationRow,
  type StockBalanceRow,
  type StockMovementRow,
  type TransferRow,
} from "../../lib/workbench";

import { ItemsList, itemPath } from "./ItemsList";
import { itemName, searchItemChoices, useItemNames, type ItemChoice } from "./items";
import { MoveStockDialog } from "./MoveStockDialog";
import { MovementKind } from "./MovementKind";
import { MovementNotice } from "./MovementParts";
import { ReceiveStockDialog } from "./ReceiveStockDialog";
import { TransfersInTransit } from "./TransfersInTransit";
import { TURNAROUND_PATH } from "./TurnaroundPage";
import { WAREHOUSES_PATH, useWarehouseNames, warehouseName } from "./warehouses";
import { useBaseCurrency } from "../../lib/base-currency";
import { formatAmount } from "@finops/api-client";

type InvTab = "items" | "balances" | "movements" | "reservations" | "transfers";

const VIEWS: ReadonlyArray<ChoiceOption<InvTab>> = [
  { value: "items", label: "Items", icon: "package" },
  { value: "balances", label: "Balances", icon: "inventory" },
  { value: "movements", label: "Movements", icon: "refresh" },
  { value: "reservations", label: "Reservations", icon: "shield" },
  { value: "transfers", label: "Transfers", icon: "send" },
];

export function InventoryPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const base = useBaseCurrency();
  const scope = useBookScope();
  const [tab, setTab] = useState<InvTab>("items");
  const [item, setItem] = useState<ItemChoice | null>(null);
  const itemId = item?.id ?? null;
  const names = useItemNames();
  const warehouses = useWarehouseNames();
  const [reservationState, setReservationState] = useState("");
  const [transferState, setTransferState] = useState("");
  const [dialog, setDialog] = useState<"receive" | "move" | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const balances = useQuery({
    queryKey: [...workspaceKeys.ledger(tenant), "inv-balances", itemId],
    staleTime: stale.accounts,
    enabled: tab === "balances",
    queryFn: ({ signal }) =>
      listStockBalances({ item_id: itemId ?? undefined, limit: 200 }, { signal }),
  });
  const movements = useQuery({
    queryKey: [...workspaceKeys.ledger(tenant), "inv-movements", itemId],
    staleTime: stale.accounts,
    enabled: tab === "movements" && itemId != null,
    queryFn: ({ signal }) =>
      listStockMovements({ item_id: itemId as string, limit: 200 }, { signal }),
  });
  const reservations = useQuery({
    queryKey: [...workspaceKeys.ledger(tenant), "inv-reservations", reservationState, itemId],
    staleTime: stale.accounts,
    enabled: tab === "reservations",
    queryFn: ({ signal }) =>
      listReservations(
        { item_id: itemId ?? undefined, state: reservationState || undefined, limit: 200 },
        { signal },
      ),
  });
  const transfers = useQuery({
    queryKey: [...workspaceKeys.ledger(tenant), "inv-transfers", transferState, itemId],
    staleTime: stale.accounts,
    enabled: tab === "transfers",
    queryFn: ({ signal }) =>
      listTransfers(
        { item_id: itemId ?? undefined, state: transferState || undefined, limit: 200 },
        { signal },
      ),
  });
  const costing = useQuery({
    queryKey: [...workspaceKeys.ledger(tenant), "inv-costing", scope.bookId],
    staleTime: stale.accounts,
    enabled: scope.bookId != null,
    queryFn: ({ signal }) => getActiveCostingPolicy(scope.bookId as string, undefined, { signal }),
  });
  const policy = (costing.data ?? null) as CostingPolicyRow | null;

  return (
    <Workbench
      title="Stock"
      actions={
        <>
          <HeaderOverflow
            actions={[
              { icon: Gauge, label: "Turnaround", onClick: () => navigate(TURNAROUND_PATH) },
              { icon: Warehouse, label: "Warehouses", onClick: () => navigate(WAREHOUSES_PATH) },
              { icon: ArrowLeftRight, label: "Move stock", onClick: () => setDialog("move") },
            ]}
          />
          <HeaderAction
            icon={PackagePlus}
            label="Receive stock"
            primary
            onClick={() => setDialog("receive")}
          />
        </>
      }
      scope={
        <>
          <BookScopeSelect scope={scope} />
          <ChoiceTiles<InvTab>
            layout="bar"
            label="Stock view"
            value={tab}
            onChange={setTab}
            options={VIEWS}
            className="w-full"
          />
        </>
      }
    >
      {notice ? <MovementNotice message={notice} onDismiss={() => setNotice(null)} /> : null}
      {policy ? (
        <Disclosure summary={`Costing: ${titleCase(policy.method)}`}>
          <FactGrid
            facts={[
              { label: "Costing method", value: titleCase(policy.method) },
              { label: "Effective from", value: fmtDate(policy.effective_from) },
              { label: "Version", value: String(policy.version) },
            ]}
          />
        </Disclosure>
      ) : null}
      {tab === "items" ? <ItemsList /> : null}
      {tab !== "items" ? (
        <div className="max-w-sm">
          <Field label="Item">
            {(control) => (
              <EntityPicker<ItemChoice>
                {...control}
                value={item}
                onChange={setItem}
                search={searchItemChoices}
                placeholder="All items"
                searchPlaceholder="Search by name or SKU"
                emptyText="No items match"
                clearable
              />
            )}
          </Field>
        </div>
      ) : null}
      {tab === "balances" ? (
        <TableCard<StockBalanceRow>
          icon="inventory"
          title="On hand"
          columns={[
            { label: "Item", width: "2fr", render: (b) => itemName(names, b.item_id) },
            {
              label: "Warehouse",
              width: "140px",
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
              width: "130px",
              align: "right",
              render: (b) => formatAmount(b.value, base),
            },
          ]}
          rows={balances.data?.items ?? []}
          getKey={(b) => `${b.item_id}-${b.warehouse_id}-${b.location_id ?? "x"}`}
          onRowClick={(b) => navigate(itemPath(b.item_id))}
          loading={balances.isLoading}
          error={balances.error ? queryError(balances.error) : null}
          onRetry={() => void balances.refetch()}
          emptyTitle="No stock balances"
        />
      ) : null}
      {tab === "movements" && itemId == null ? (
        <EmptyState icon="search" message="Choose an item." />
      ) : null}
      {tab === "movements" && itemId != null ? (
        <TableCard<StockMovementRow>
          icon="refresh"
          title="Movements"
          columns={[
            { label: "Date", width: "110px", render: (m) => fmtDate(m.accounting_date) },
            { label: "Kind", width: "190px", render: (m) => <MovementKind kind={m.kind} /> },
            {
              label: "Warehouse",
              width: "140px",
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
          loading={itemId != null && movements.isLoading}
          error={movements.error ? queryError(movements.error) : null}
          onRetry={() => void movements.refetch()}
          emptyTitle="No movements"
        />
      ) : null}
      {tab === "reservations" ? (
        <TableCard<ReservationRow>
          icon="shield"
          title="Reservations"
          columns={[
            { label: "Item", width: "2fr", render: (r) => itemName(names, r.item_id) },
            { label: "Initial", width: "100px", align: "right", render: (r) => r.qty_initial },
            {
              label: "Outstanding",
              width: "110px",
              align: "right",
              render: (r) => r.qty_outstanding,
            },
            {
              label: "State",
              width: "100px",
              render: (r) => <Badge tone={statusTone(r.state)}>{titleCase(r.state)}</Badge>,
            },
            { label: "Expires", width: "110px", render: (r) => fmtDate(r.expires_on) },
          ]}
          rows={reservations.data?.items ?? []}
          getKey={(r) => r.reservation_id}
          loading={reservations.isLoading}
          error={reservations.error ? queryError(reservations.error) : null}
          onRetry={() => void reservations.refetch()}
          filter={{
            extra: (
              <Select
                size="md"
                value={reservationState}
                onChange={(e) => setReservationState(e.currentTarget.value)}
                aria-label="Reservation state"
              >
                <option value="">All states</option>
                <option value="ACTIVE">Active</option>
                <option value="RELEASED">Released</option>
                <option value="CONSUMED">Consumed</option>
              </Select>
            ),
          }}
          emptyTitle="No reservations"
        />
      ) : null}
      {tab === "transfers" ? (
        <TransfersInTransit itemId={itemId ?? undefined} onDone={setNotice} />
      ) : null}
      {tab === "transfers" ? (
        <TableCard<TransferRow>
          icon="arrow"
          title="Transfers"
          columns={[
            { label: "Item", width: "2fr", render: (t) => itemName(names, t.item_id) },
            {
              label: "From",
              width: "140px",
              render: (t) => warehouseName(warehouses, t.from_warehouse_id),
            },
            {
              label: "To",
              width: "140px",
              render: (t) => warehouseName(warehouses, t.to_warehouse_id),
            },
            { label: "Shipped", width: "90px", align: "right", render: (t) => t.qty_shipped },
            { label: "Received", width: "90px", align: "right", render: (t) => t.qty_received },
            {
              label: "State",
              width: "100px",
              render: (t) => <Badge tone={statusTone(t.state)}>{titleCase(t.state)}</Badge>,
            },
            { label: "Dispatched", width: "110px", render: (t) => fmtDate(t.dispatch_date) },
          ]}
          rows={transfers.data?.items ?? []}
          getKey={(t) => t.transfer_id}
          loading={transfers.isLoading}
          error={transfers.error ? queryError(transfers.error) : null}
          onRetry={() => void transfers.refetch()}
          filter={{
            extra: (
              <Select
                size="md"
                value={transferState}
                onChange={(e) => setTransferState(e.currentTarget.value)}
                aria-label="Transfer state"
              >
                <option value="">All states</option>
                <option value="IN_TRANSIT">In transit</option>
                <option value="COMPLETED">Completed</option>
                <option value="CANCELLED">Cancelled</option>
              </Select>
            ),
          }}
          emptyTitle="No transfers"
        />
      ) : null}
      {dialog === "receive" ? (
        <ReceiveStockDialog
          item={null}
          onOpenChange={(open) => !open && setDialog(null)}
          onDone={setNotice}
        />
      ) : null}
      {dialog === "move" ? (
        <MoveStockDialog
          item={null}
          onOpenChange={(open) => !open && setDialog(null)}
          onDone={setNotice}
        />
      ) : null}
    </Workbench>
  );
}
