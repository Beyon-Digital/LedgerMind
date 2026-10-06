//! `screen.inventory` (expert-workbench) — "Stock and costs": stock
//! balances with the item-level movement journal, reservations, transfers,
//! and the active costing policy for the scoped book. Movements are
//! item-scoped on the wire (`item_id` required) so the tab asks for one.

import { useState } from "react";
import { useQuery } from "@tanstack/react-query";

import { Badge, Select } from "@finops/ui";
import { stale, workspaceKeys } from "../../lib/query";
import { navigate } from "../../lib/router";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  BookScopeSelect,
  FactGrid,
  ScopeTabs,
  TableCard,
  Workbench,
  displayMoney,
  fmtDate,
  shortId,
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

type InvTab = "balances" | "movements" | "reservations" | "transfers";

const isUuid = (v: string) =>
  /^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$/.test(v.trim());

export function InventoryPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const scope = useBookScope();
  const [tab, setTab] = useState<InvTab>("balances");
  const [itemFilter, setItemFilter] = useState("");
  const itemId = isUuid(itemFilter) ? itemFilter.trim() : null;
  const [reservationState, setReservationState] = useState("");
  const [transferState, setTransferState] = useState("");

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
      title="Stock and costs"
      subtitle="On-hand quantities, movements, and valuation — by item and warehouse."
      scope={
        <>
          <BookScopeSelect scope={scope} />
          <ScopeTabs<InvTab>
            value={tab}
            onChange={setTab}
            options={[
              { value: "balances", label: "Balances" },
              { value: "movements", label: "Movements" },
              { value: "reservations", label: "Reservations" },
              { value: "transfers", label: "Transfers" },
            ]}
          />
        </>
      }
    >
      {policy ? (
        <FactGrid
          facts={[
            { label: "Costing method", value: titleCase(policy.method) },
            { label: "Effective from", value: fmtDate(policy.effective_from) },
            { label: "Policy", value: shortId(policy.policy_id) },
            { label: "Version", value: String(policy.version) },
          ]}
        />
      ) : null}
      <TableCard
        title="Item scope"
        subtitle="Movements are item-scoped on the wire — filter all tables by an item id, or pick one from the balances table."
        columns={[{ label: "", render: () => "" }]}
        rows={[]}
        getKey={(_, i) => i}
        emptyTitle=""
        filter={{
          search: itemFilter,
          onSearchChange: setItemFilter,
          searchPlaceholder: "Item id (UUID)…",
        }}
      />
      {tab === "balances" ? (
        <TableCard<StockBalanceRow>
          title="On hand"
          subtitle="Physical and reserved quantities per item/warehouse."
          columns={[
            { label: "Item", width: "110px", render: (b) => shortId(b.item_id) },
            { label: "Warehouse", width: "110px", render: (b) => shortId(b.warehouse_id) },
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
              width: "130px",
              align: "right",
              render: (b) => displayMoney(b.value),
            },
            {
              label: "Last seq",
              width: "80px",
              align: "right",
              render: (b) => String(b.last_movement_seq),
            },
          ]}
          rows={balances.data?.items ?? []}
          getKey={(b) => `${b.item_id}-${b.warehouse_id}-${b.location_id ?? "x"}`}
          onRowClick={(b) => navigate(`/app/tools/inventory/items/${b.item_id}`)}
          loading={balances.isLoading}
          error={balances.error ? queryError(balances.error) : null}
          onRetry={() => void balances.refetch()}
          emptyTitle="No stock balances"
          emptyBody="Nothing on hand for this scope."
        />
      ) : null}
      {tab === "movements" ? (
        <TableCard<StockMovementRow>
          title="Movements"
          subtitle={
            itemId
              ? `Movement journal for item ${shortId(itemId)}`
              : "Pick an item (id above or a balances row) to see its movement journal."
          }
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
          loading={itemId != null && movements.isLoading}
          error={movements.error ? queryError(movements.error) : null}
          onRetry={() => void movements.refetch()}
          emptyTitle={itemId ? "No movements" : "Item id needed"}
          emptyBody={
            itemId
              ? "No stock movements for this item."
              : "The movements read is item-scoped — supply an item id above."
          }
        />
      ) : null}
      {tab === "reservations" ? (
        <TableCard<ReservationRow>
          title="Reservations"
          subtitle="Stock held against source documents."
          columns={[
            { label: "Item", width: "110px", render: (r) => shortId(r.item_id) },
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
            { label: "Source", width: "110px", render: (r) => shortId(r.source_document_id) },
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
          emptyBody="No stock reservations in this scope."
        />
      ) : null}
      {tab === "transfers" ? (
        <TableCard<TransferRow>
          title="Transfers"
          subtitle="Warehouse-to-warehouse stock movements."
          columns={[
            { label: "Item", width: "110px", render: (t) => shortId(t.item_id) },
            { label: "From", width: "100px", render: (t) => shortId(t.from_warehouse_id) },
            { label: "To", width: "100px", render: (t) => shortId(t.to_warehouse_id) },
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
          emptyBody="No stock transfers in this scope."
        />
      ) : null}
    </Workbench>
  );
}
