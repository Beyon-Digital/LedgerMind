//! Items, warehouses and places by the names people gave them. A row that names
//! something this list does not have says what kind of thing it is, never its id.

import { useQuery } from "@tanstack/react-query";

import {
  listLocations,
  listStockItems,
  listWarehouses,
  suiteKeys,
  type StockItem,
} from "./items";
import { stale } from "./query";
import { useActiveTenant } from "./ui-hooks";

export interface StockNames {
  items: StockItem[];
  loading: boolean;
  item: (id: string) => string;
  unit: (id: string) => string;
  warehouse: (id: string) => string;
  /** The code of a place in a warehouse, or null for none or the only one. */
  place: (id: string | null | undefined) => string | null;
}

export function useStockNames(): StockNames {
  const tenant = useActiveTenant();
  const items = useQuery({
    queryKey: suiteKeys(tenant).stockItems(),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listStockItems({ signal }),
  });
  const warehouses = useQuery({
    queryKey: suiteKeys(tenant).warehouses(),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listWarehouses({ signal }),
  });
  const places = useQuery({
    queryKey: suiteKeys(tenant).locations(),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listLocations({ signal }),
  });
  const found = (id: string) => items.data?.find((row) => row.item_id === id);
  return {
    items: items.data ?? [],
    loading: items.isLoading,
    item: (id) => found(id)?.name ?? "Item",
    unit: (id) => found(id)?.base_uom ?? "",
    warehouse: (id) =>
      warehouses.data?.find((row) => row.warehouse_id === id)?.name ??
      "Warehouse",
    place: (id) => {
      const place = places.data?.find((row) => row.location_id === id);
      return place && !place.is_default ? place.code : null;
    },
  };
}
