//! Warehouse lookups shared by the inventory screens: an id → warehouse map so
//! tables show what a warehouse is called, never a placeholder or an id.

import { useQuery } from "@tanstack/react-query";

import { stale } from "../../lib/query";
import { listWarehouses, stockKeys, type WarehouseRow } from "./stockApi";

/** Where the warehouse list lives. */
export const WAREHOUSES_PATH = "/app/tools/inventory/warehouses";

const NAME_PAGE_SIZE = 200;
const NAME_MAX_PAGES = 10;
const EMPTY = new Map<string, WarehouseRow>();

/** Every warehouse (bounded), keyed by id, for resolving names in tables. */
export function useWarehouseNames(): Map<string, WarehouseRow> {
  const query = useQuery({
    queryKey: [...stockKeys.warehouses("ANY"), "names"],
    staleTime: stale.accounts,
    queryFn: async ({ signal }) => {
      const found = new Map<string, WarehouseRow>();
      let cursor: string | undefined;
      for (let page = 0; page < NAME_MAX_PAGES; page++) {
        const res = await listWarehouses(
          { lifecycle: "ANY", limit: NAME_PAGE_SIZE, cursor },
          { signal },
        );
        for (const warehouse of res.items) found.set(warehouse.warehouse_id, warehouse);
        if (!res.next_cursor) break;
        cursor = res.next_cursor;
      }
      return found;
    },
  });
  return query.data ?? EMPTY;
}

/** The warehouse's name; before the names load (or if it is no longer listed)
 * a plain word, never an id. */
export function warehouseName(
  names: Map<string, WarehouseRow>,
  id: string | null | undefined,
): string {
  const found = id ? names.get(id) : undefined;
  return found ? found.name : "Warehouse";
}
