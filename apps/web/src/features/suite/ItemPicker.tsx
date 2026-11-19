//! Pick a catalog item for an invoice or bill line. Searches by name or code,
//! never shows an id, and hands back the whole item so the line can fill its
//! description, unit and price.

import { EntityPicker, Field, type PickerItem } from "@finops/ui/primitives";

import { listCatalogItems, type CatalogItem } from "./api";
import { itemDetail } from "../items/itemModel";

export interface ItemChoice extends PickerItem {
  item: CatalogItem;
}

export function itemChoice(item: CatalogItem): ItemChoice {
  return { id: item.catalog_item_id, label: item.label, detail: itemDetail(item), item };
}

export async function searchCatalogChoices(
  query: string,
  signal: AbortSignal,
): Promise<ItemChoice[]> {
  const page = await listCatalogItems(
    { q: query || undefined, status: "ACTIVE", limit: 25 },
    { signal },
  );
  return page.items.map(itemChoice);
}

export function ItemPicker({
  value,
  onChange,
  disabled,
  label = "Item",
  help = "Optional. Fills the description, unit and price.",
}: {
  value: ItemChoice | null;
  onChange: (choice: ItemChoice | null) => void;
  disabled?: boolean;
  label?: string;
  help?: string;
}) {
  return (
    <Field label={label} help={help}>
      {(c) => (
        <EntityPicker
          id={c.id}
          aria-describedby={c["aria-describedby"]}
          value={value}
          onChange={onChange}
          search={searchCatalogChoices}
          placeholder="No item"
          searchPlaceholder="Search items by name or code"
          emptyText="No items match."
          disabled={disabled}
          clearable
        />
      )}
    </Field>
  );
}
