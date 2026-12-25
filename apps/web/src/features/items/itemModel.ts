//! Pure rules for the item master (roadmap Phase 4, spec party-item-data 5.1):
//! HSN/SAC and tax category checks, and the labels the item screens show.

import type { CatalogItem } from "../suite/api";

/** HSN (goods) and SAC (services) codes are 4, 6 or 8 digits. */
export function hsnSacError(value: string): string | null {
  const v = value.trim();
  if (!v) return null;
  return /^\d{4}(\d{2}(\d{2})?)?$/.test(v) ? null : "Use 4, 6 or 8 digits.";
}

/** Starter categories. The tax packs' determination rules match on these
 * lowercase slugs; any other slug is allowed. */
export const TAX_CATEGORY_SUGGESTIONS: readonly string[] = [
  "goods",
  "services",
  "capital-goods",
  "exempt",
  "nil-rated",
  "zero-rated",
  "non-gst",
];

/** The Indian GST rate slabs an item can be categorised by. The India pack
 * picks CGST and SGST, or IGST, from the slab and the place of supply. */
export const INDIA_SLAB_CATEGORIES: readonly string[] = ["gst-0", "gst-5", "gst-18", "gst-40"];

/** The rates an item can be given, in words. The older 12% and 28% slabs ended
 * in 2025 and are not offered; an item that has one keeps it. */
export const INDIA_RATE_OPTIONS: ReadonlyArray<{ value: string; label: string }> = [
  { value: "gst-0", label: "0%" },
  { value: "gst-5", label: "5%" },
  { value: "gst-18", label: "18%" },
  { value: "gst-40", label: "40%" },
  { value: "exempt", label: "Exempt" },
  { value: "nil-rated", label: "Nil rated" },
];

export function rateLabel(category: string): string {
  const known = INDIA_RATE_OPTIONS.find((o) => o.value === category)?.label;
  if (known) return known;
  const slab = /^gst-(\d+)$/.exec(category);
  return slab ? `${slab[1]}%` : category;
}

/** The categories to suggest for a workspace: the India slabs first when its
 * country is India. Any other slug is still allowed. Changing an item never
 * changes a saved draft line or an issued document; it changes the next
 * determination. */
export function taxCategorySuggestions(country: string | null | undefined): readonly string[] {
  return country?.toUpperCase() === "IN"
    ? [...INDIA_SLAB_CATEGORIES, ...TAX_CATEGORY_SUGGESTIONS]
    : TAX_CATEGORY_SUGGESTIONS;
}

export function taxCategoryError(value: string): string | null {
  const v = value.trim();
  if (!v) return null;
  return /^[a-z][a-z0-9_-]{0,30}$/.test(v)
    ? null
    : "Use lowercase letters, digits, dashes and underscores, starting with a letter.";
}

export function skuError(value: string): string | null {
  const v = value.trim();
  if (!v) return "Enter a code for this item.";
  return v.length <= 63 ? null : "Use up to 63 characters.";
}

/** The price a line should start from: the item's base price in `currency`. */
export function priceFor(item: Pick<CatalogItem, "prices">, currency: string): string | null {
  return item.prices.find((p) => p.currency === currency.toUpperCase())?.unit_price ?? null;
}

/** "9983 · services · Tracked in stock" under an item's name. */
export function itemDetail(item: CatalogItem): string {
  return [
    item.sku,
    item.hsn_sac ? `${item.item_kind === "SERVICE" ? "SAC" : "HSN"} ${item.hsn_sac}` : null,
    // An India rate slab reads as its rate; any other category as it is.
    item.tax_category && /^gst-\d+$/.test(item.tax_category)
      ? `GST ${rateLabel(item.tax_category)}`
      : item.tax_category,
    item.inv_item_id ? "In stock" : null,
  ]
    .filter(Boolean)
    .join(" · ");
}

/** Drop trailing zeros of a four-decimal price for display and editing:
 * "1500.0000" becomes "1500". The digits are never converted to a number. */
export function trimPrice(text: string): string {
  return text.includes(".") ? text.replace(/0+$/, "").replace(/\.$/, "") : text;
}
