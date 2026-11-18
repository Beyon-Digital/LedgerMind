//! Item lookups shared by the inventory screens: a debounced search value,
//! the picker's search function, and an id → name map so tables show what an
//! item is called instead of a shortened id.

import { useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";

import type { PickerItem } from "@finops/ui/primitives";

import { stale } from "../../lib/query";
import { listStockItems, suiteKeys, type StockItem } from "../suite/api";

export const ITEM_PAGE_SIZE = 50;
const NAME_PAGE_SIZE = 200;
const NAME_MAX_PAGES = 10;

export function useDebouncedValue<T>(value: T, delayMs = 250): T {
  const [debounced, setDebounced] = useState(value);
  useEffect(() => {
    const timer = setTimeout(() => setDebounced(value), delayMs);
    return () => clearTimeout(timer);
  }, [value, delayMs]);
  return debounced;
}

export interface ItemChoice extends PickerItem {
  sku: string;
}

export function toChoice(item: StockItem): ItemChoice {
  return { id: item.item_id, label: item.name, detail: item.sku, sku: item.sku };
}

/** The EntityPicker `search` for items: by name or SKU, never by id. */
export async function searchItemChoices(query: string, signal: AbortSignal): Promise<ItemChoice[]> {
  const page = await listStockItems({ q: query || undefined, limit: 25 }, { signal });
  return page.items.map(toChoice);
}

const EMPTY = new Map<string, StockItem>();

/** Every item (bounded), keyed by id, for resolving names in tables. */
export function useItemNames(): Map<string, StockItem> {
  const query = useQuery({
    queryKey: [...suiteKeys.items(""), "names"],
    staleTime: stale.accounts,
    queryFn: async ({ signal }) => {
      const found = new Map<string, StockItem>();
      let cursor: string | undefined;
      for (let page = 0; page < NAME_MAX_PAGES; page++) {
        const res = await listStockItems({ limit: NAME_PAGE_SIZE, cursor }, { signal });
        for (const item of res.items) found.set(item.item_id, item);
        if (!res.next_cursor) break;
        cursor = res.next_cursor;
      }
      return found;
    },
  });
  return query.data ?? EMPTY;
}

/** The item's name; before the names load (or if it is no longer listed) a
 * plain word, never an id. */
export function itemName(names: Map<string, StockItem>, id: string | null | undefined): string {
  const found = id ? names.get(id) : undefined;
  return found ? found.name : "Item";
}

/** Warehouses have no name read yet, so they are labelled by kind only. */
export const WAREHOUSE_LABEL = "Warehouse";
