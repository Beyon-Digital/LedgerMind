//! What the stock movement dialogs read before they let a person submit: the
//! active warehouses, a warehouse's locations, the balance the movement acts on
//! (with the version a count must carry), and the workspace's account roles.
//! Everything stays decimal text from the server; arithmetic is exact (`./decimal`).

import { useQuery } from "@tanstack/react-query";

import { usePrimaryBook } from "../../lib/finance";
import { stale } from "../../lib/query";
import { listStockBalances, type StockBalanceRow } from "../../lib/workbench";
import { ZERO, parseDec, type Dec } from "./decimal";
import {
  getStockDefaults,
  listLocations,
  listWarehouses,
  stockKeys,
  type LocationRow,
  type StockDefaults,
  type WarehouseRow,
} from "./stockApi";

/** Today's date as the accounting date a movement defaults to. */
export const today = (): string => new Date().toISOString().slice(0, 10);

const DATE = /^\d{4}-\d{2}-\d{2}$/;

/** A usable accounting date, or the sentence saying what is wrong. */
export function dateError(value: string): string | null {
  return DATE.test(value) && !Number.isNaN(Date.parse(value)) ? null : "Enter a date.";
}

/** The item a movement acts on, as the dialogs need it. */
export interface MovementItem {
  item_id: string;
  sku: string;
  name: string;
  base_uom: string;
}

export function useActiveWarehouses() {
  return useQuery({
    queryKey: stockKeys.warehouses("ACTIVE"),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listWarehouses({ lifecycle: "ACTIVE", limit: 200 }, { signal }),
  });
}

export function useWarehouseLocations(warehouseId: string | null) {
  return useQuery({
    queryKey: stockKeys.locationsOf(warehouseId),
    staleTime: stale.accounts,
    enabled: warehouseId != null,
    queryFn: ({ signal }) =>
      listLocations({ warehouse_id: warehouseId as string, limit: 200 }, { signal }),
  });
}

export function useMovementDefaults() {
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const defaults = useQuery({
    queryKey: stockKeys.defaults(bookId),
    staleTime: stale.accounts,
    enabled: bookId != null,
    queryFn: ({ signal }) => getStockDefaults(bookId as string, { signal }),
  });
  return {
    bookId,
    defaults: defaults.data as StockDefaults | undefined,
    loading: book.isPending || (bookId != null && defaults.isPending),
    error: book.error ?? defaults.error ?? null,
    /** True once the workspace has chosen how stock is valued. */
    costingChosen: defaults.data ? defaults.data.costing_policy !== null : false,
  };
}

/** The stock a movement acts on, as the server last said it. */
export interface BalanceReading {
  /** Physical quantity on hand. */
  quantity: Dec;
  /** Quantity earmarked for a demand: it cannot be taken out. */
  reserved: Dec;
  /** Value of the stock, four decimals. */
  value: Dec;
  /** Unit cost with up to eight decimals. */
  unitCost: Dec;
  /** The balance's `row_version`; a count carries it. `0` for a balance that
   * has never held stock. */
  version: number;
}

const NO_STOCK: BalanceReading = {
  quantity: ZERO,
  reserved: ZERO,
  value: ZERO,
  unitCost: ZERO,
  version: 0,
};

function readingOf(row: StockBalanceRow): BalanceReading | null {
  const quantity = parseDec(row.qty_physical, 12);
  const reserved = parseDec(row.qty_reserved, 12);
  const value = parseDec(row.value, 4);
  const unitCost = parseDec(row.unit_cost, 8);
  return quantity && reserved && value && unitCost
    ? { quantity, reserved, value, unitCost, version: row.row_version }
    : null;
}

export type BalanceState =
  | { status: "idle" }
  | { status: "loading" }
  | { status: "error"; retry: () => void }
  | { status: "ready"; reading: BalanceReading; retry: () => void };

/** The balance of `itemId` in a warehouse's location (the default location when
 * `locationId` is `null`). It is always read fresh: a count must carry the
 * version of the balance it was computed from, never a cached one. */
export function useBalanceReading(
  itemId: string | null,
  warehouseId: string | null,
  locationId: string | null,
): BalanceState {
  const locations = useWarehouseLocations(warehouseId);
  const balances = useQuery({
    queryKey: stockKeys.balance(itemId, warehouseId),
    staleTime: 0,
    gcTime: 0,
    refetchOnWindowFocus: false,
    enabled: itemId != null && warehouseId != null,
    queryFn: ({ signal }) =>
      listStockBalances(
        { item_id: itemId as string, warehouse_id: warehouseId as string, limit: 200 },
        { signal },
      ),
  });
  if (itemId == null || warehouseId == null) return { status: "idle" };
  const retry = () => {
    void locations.refetch();
    void balances.refetch();
  };
  if (locations.isError || balances.isError) return { status: "error", retry };
  if (locations.isPending || balances.isPending || balances.isFetching) {
    return { status: "loading" };
  }
  const places: LocationRow[] = locations.data?.items ?? [];
  const placeId = locationId ?? places.find((l) => l.is_default)?.location_id ?? null;
  const row = balances.data?.items.find((b) => b.location_id === placeId);
  if (!row) return { status: "ready", reading: NO_STOCK, retry };
  const reading = readingOf(row);
  return reading ? { status: "ready", reading, retry } : { status: "error", retry };
}

export type { WarehouseRow };
