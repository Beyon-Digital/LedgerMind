//! What the stock movement dialogs read before they let a person submit: the
//! active warehouses, a warehouse's locations, the balance the movement acts on
//! (with the version a count must carry), and the workspace's account roles.
//! Everything stays decimal text from the server; arithmetic is exact (`./decimal`).

import { useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { businessToday } from "@finops/api-client";

import { usePrimaryBook } from "../../lib/finance";
import { stale, workspaceKeys } from "../../lib/query";
import { newAttemptKey } from "../suite/api";
import { listStockBalances, type StockBalanceRow } from "../../lib/workbench";
import { ZERO, parseDec, ratio, sign, type Dec } from "./decimal";
import { isOutcomeUnknown } from "./errors";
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
export const today = (): string => businessToday();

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
  const loading = book.isPending || (bookId != null && defaults.isPending);
  const failed = !loading && (book.isError || defaults.isError);
  return {
    bookId,
    defaults: defaults.data as StockDefaults | undefined,
    loading,
    /** The book or the workspace's stock settings could not be read. Nothing
     * can be said about them, so a screen must not call them unset. */
    failed,
    /** True once the settings are known: not loading and not failed. */
    settled: !loading && !failed,
    retry: () => {
      void book.refetch();
      void defaults.refetch();
    },
    /** True once the workspace has chosen how stock is valued. */
    costingChosen: defaults.data ? defaults.data.costing_policy !== null : false,
  };
}

/** One attempt at a movement command. The key is kept while the outcome is
 * unknown (the connection dropped and the server's record could not be read),
 * so submitting again replays the same command and it is recorded once; it is
 * replaced only when the command succeeded or was refused for good. */
export function useAttempt(prefix: string) {
  const client = useQueryClient();
  const key = useRef(newAttemptKey(prefix));
  const [unconfirmed, setUnconfirmed] = useState(false);
  return {
    key: () => key.current,
    /** An earlier submit may have been recorded: the form is locked to what
     * was sent, and the next submit confirms it. */
    unconfirmed,
    succeeded: () => {
      key.current = newAttemptKey(prefix);
      setUnconfirmed(false);
    },
    failed: (reason: unknown) => {
      if (isOutcomeUnknown(reason)) {
        setUnconfirmed(true);
        return;
      }
      key.current = newAttemptKey(prefix);
      setUnconfirmed(false);
    },
    /** Closing with an unknown outcome refreshes what the page shows, so the
     * stock is read as the server has it. */
    close: (onOpenChange: (open: boolean) => void) => (open: boolean) => {
      if (!open && unconfirmed) void client.invalidateQueries({ queryKey: workspaceKeys.tenant() });
      onOpenChange(open);
    },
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
  /** Average unit cost, `value / quantity` to eight decimals: the server's own
   * rule (`stock::average_cost`). The balance read shows the cost to four
   * decimals only, so it is derived here, never read. */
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
  if (!quantity || !reserved || !value) return null;
  const unitCost = sign(quantity) > 0 ? ratio(value, quantity, 8) : ZERO;
  return { quantity, reserved, value, unitCost, version: row.row_version };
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
    // A dropped connection must not swap the stock under a command whose
    // outcome is still unknown.
    refetchOnReconnect: false,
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
