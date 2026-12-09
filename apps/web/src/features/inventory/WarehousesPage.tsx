//! Warehouses: where stock is kept. Lists each warehouse by name and code with
//! its locations, on-hand value and status; creates warehouses and locations;
//! deactivates an empty warehouse behind a confirm dialog; and asks for the
//! costing method when none is chosen yet. Nothing here shows an id.

import { useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { CircleCheck, CircleOff, Plus } from "@finops/ui/icons";
import { PageHeader } from "@finops/ui";
import { Badge, Button, EmptyState, IconChip, InlineError, Skeleton } from "@finops/ui/primitives";

import { HeaderAction } from "../../app/HeaderAction";
import { usePrimaryBook } from "../../lib/finance";
import { stale } from "../../lib/query";
import { queryError } from "../../lib/ui-hooks";
import { CostingMethodSetup, costingMethodLabel } from "./CostingMethodSetup";
import {
  getStockDefaults,
  listLocations,
  listWarehouses,
  stockKeys,
  type LocationRow,
  type WarehouseRow,
} from "./stockApi";
import { DeactivateWarehouseDialog, LocationDialog, WarehouseDialog } from "./WarehouseDialogs";
import { useBaseCurrency } from "../../lib/base-currency";
import { formatAmount } from "@finops/api-client";

const plural = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

export function WarehousesPage(): React.JSX.Element {
  const base = useBaseCurrency();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const warehouses = useQuery({
    queryKey: stockKeys.warehouses("ANY"),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listWarehouses({ lifecycle: "ANY", limit: 200 }, { signal }),
  });
  const locations = useQuery({
    queryKey: stockKeys.locations(),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listLocations({ limit: 200 }, { signal }),
  });
  const defaults = useQuery({
    queryKey: stockKeys.defaults(bookId),
    staleTime: stale.accounts,
    enabled: bookId != null,
    queryFn: ({ signal }) => getStockDefaults(bookId as string, { signal }),
  });
  const [creating, setCreating] = useState(false);
  const [addingTo, setAddingTo] = useState<WarehouseRow | null>(null);
  const [deactivating, setDeactivating] = useState<WarehouseRow | null>(null);

  const byWarehouse = useMemo(() => {
    const grouped = new Map<string, LocationRow[]>();
    for (const location of locations.data?.items ?? []) {
      const list = grouped.get(location.warehouse_id) ?? [];
      list.push(location);
      grouped.set(location.warehouse_id, list);
    }
    return grouped;
  }, [locations.data]);

  const rows = warehouses.data?.items ?? [];
  const policy = defaults.data?.costing_policy ?? null;
  const needsMethod = bookId != null && defaults.data != null && policy === null;

  return (
    <div className="lm-page">
      <PageHeader
        title="Warehouses"
        actions={
          rows.length > 0 ? (
            <HeaderAction
              icon={Plus}
              label="New warehouse"
              primary
              onClick={() => setCreating(true)}
            />
          ) : null
        }
      />
      <div className="mt-4 flex max-w-reading flex-col gap-6 px-2">
        {needsMethod && bookId ? <CostingMethodSetup bookId={bookId} /> : null}
        {policy ? (
          <p className="m-0 text-sm text-text-2">
            {costingMethodLabel(policy.method)} from{" "}
            <span className="tabular-nums">{policy.effective_from}</span>
          </p>
        ) : null}
        {warehouses.isPending ? (
          <div role="status" aria-label="Loading warehouses" className="flex flex-col gap-2">
            <Skeleton className="h-11 w-full" />
            <Skeleton className="h-11 w-full" />
          </div>
        ) : warehouses.error ? (
          <InlineError
            message={queryError(warehouses.error)}
            action={
              <Button size="compact" onClick={() => void warehouses.refetch()}>
                Try again
              </Button>
            }
          />
        ) : rows.length === 0 ? (
          <EmptyState
            icon="workspace"
            message="No warehouses yet."
            action={
              <Button variant="primary" onClick={() => setCreating(true)}>
                <Plus aria-hidden="true" />
                New warehouse
              </Button>
            }
          />
        ) : (
          <ul aria-label="Warehouses" className="m-0 flex list-none flex-col p-0">
            {rows.map((warehouse) => {
              const active = warehouse.lifecycle === "ACTIVE";
              const places = byWarehouse.get(warehouse.warehouse_id) ?? [];
              return (
                <li
                  key={warehouse.warehouse_id}
                  className="flex flex-col gap-3 border-b border-border py-3 last:border-b-0"
                >
                  <div className="flex flex-wrap items-center justify-between gap-3">
                    <div className="flex min-w-0 items-center gap-3">
                      <IconChip
                        icon={active ? "workspace" : "close"}
                        tone={active ? "accent" : "muted"}
                      />
                      <div className="flex min-w-0 flex-col gap-1">
                        <span className="text-sm font-medium text-text">{warehouse.name}</span>
                        <span className="text-xs text-text-3">
                          {warehouse.code} ·{" "}
                          {plural(warehouse.location_count, "location", "locations")} · On hand{" "}
                          <span className="whitespace-nowrap tabular-nums">
                            {formatAmount(warehouse.on_hand_value, base)}
                          </span>
                        </span>
                      </div>
                    </div>
                    <div className="flex flex-wrap items-center gap-2">
                      <Badge tone={active ? "success" : "neutral"} className="gap-1">
                        {active ? (
                          <CircleCheck aria-hidden="true" className="size-4 stroke-icon" />
                        ) : (
                          <CircleOff aria-hidden="true" className="size-4 stroke-icon" />
                        )}
                        {active ? "Active" : "Inactive"}
                      </Badge>
                      {active ? (
                        <>
                          <Button
                            size="compact"
                            variant="secondary"
                            aria-label={`Add a location to ${warehouse.name}`}
                            onClick={() => setAddingTo(warehouse)}
                          >
                            <Plus aria-hidden="true" />
                            Add location
                          </Button>
                          <Button
                            size="compact"
                            variant="destructive"
                            aria-label={`Deactivate ${warehouse.name}`}
                            onClick={() => setDeactivating(warehouse)}
                          >
                            Deactivate
                          </Button>
                        </>
                      ) : null}
                    </div>
                  </div>
                  {places.length > 0 ? (
                    <ul
                      aria-label={`Locations in ${warehouse.name}`}
                      className="m-0 flex list-none flex-wrap gap-x-4 gap-y-1 p-0 text-xs text-text-2"
                    >
                      {places.map((location) => (
                        <li key={location.location_id}>
                          {location.code}
                          {location.is_default ? " (default)" : ""}
                        </li>
                      ))}
                    </ul>
                  ) : null}
                </li>
              );
            })}
          </ul>
        )}
      </div>
      {creating ? <WarehouseDialog open onOpenChange={(o) => !o && setCreating(false)} /> : null}
      {addingTo ? (
        <LocationDialog
          key={addingTo.warehouse_id}
          warehouse={addingTo}
          open
          onOpenChange={(o) => !o && setAddingTo(null)}
        />
      ) : null}
      {deactivating ? (
        <DeactivateWarehouseDialog
          key={deactivating.warehouse_id}
          warehouse={deactivating}
          open
          onOpenChange={(o) => !o && setDeactivating(null)}
        />
      ) : null}
    </div>
  );
}
