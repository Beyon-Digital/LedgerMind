import { describe, expect, it } from "vitest";

import type { CatalogItem } from "../suite/api";
import {
  hsnSacError,
  itemDetail,
  priceFor,
  skuError,
  taxCategoryError,
  taxCategorySuggestions,
  trimPrice,
  INDIA_SLAB_CATEGORIES,
  TAX_CATEGORY_SUGGESTIONS,
} from "./itemModel";

describe("tax category suggestions", () => {
  it("puts the India GST slabs first for an India workspace, in either case", () => {
    expect(INDIA_SLAB_CATEGORIES).toEqual(["gst-0", "gst-5", "gst-18", "gst-40"]);
    for (const country of ["IN", "in"]) {
      expect(taxCategorySuggestions(country)).toEqual([
        ...INDIA_SLAB_CATEGORIES,
        ...TAX_CATEGORY_SUGGESTIONS,
      ]);
    }
  });

  it("keeps the starter categories for any other country or none yet", () => {
    for (const country of ["US", "GB", "", null, undefined]) {
      expect(taxCategorySuggestions(country)).toEqual(TAX_CATEGORY_SUGGESTIONS);
    }
  });

  it("only suggests categories the item screen accepts", () => {
    for (const slug of taxCategorySuggestions("IN")) expect(taxCategoryError(slug)).toBeNull();
  });
});

const item = (over: Partial<CatalogItem> = {}): CatalogItem => ({
  catalog_item_id: "i1",
  sku: "WID-1",
  label: "Widget",
  description: "",
  item_kind: "GOOD",
  uom_code: "EA",
  status: "ACTIVE",
  row_version: 1,
  hsn_sac: null,
  tax_category: null,
  inv_item_id: null,
  stock_name: null,
  prices: [],
  ...over,
});

describe("item rules", () => {
  it("accepts exactly 4, 6 or 8 digits for HSN or SAC", () => {
    for (const ok of ["", "9983", "998314", "99831400", " 9983 "])
      expect(hsnSacError(ok)).toBeNull();
    for (const bad of ["998", "99831", "9983140", "998314001", "99A3", "9983.1"])
      expect(hsnSacError(bad)).toBeTruthy();
  });

  it("checks tax category slugs and SKUs", () => {
    expect(taxCategoryError("capital-goods")).toBeNull();
    expect(taxCategoryError("")).toBeNull();
    expect(taxCategoryError("Capital Goods")).toBeTruthy();
    expect(taxCategoryError("1goods")).toBeTruthy();
    expect(skuError("")).toBeTruthy();
    expect(skuError("x".repeat(64))).toBeTruthy();
    expect(skuError("WID-1")).toBeNull();
  });

  it("finds the price in the document currency without converting it", () => {
    const priced = item({
      prices: [
        { currency: "INR", unit_price: "1500.0000" },
        { currency: "USD", unit_price: "18.5000" },
      ],
    });
    expect(priceFor(priced, "inr")).toBe("1500.0000");
    expect(priceFor(priced, "EUR")).toBeNull();
    expect(trimPrice("1500.0000")).toBe("1500");
    expect(trimPrice("18.5000")).toBe("18.5");
    expect(trimPrice("0.0001")).toBe("0.0001");
  });

  it("describes an item in one line", () => {
    expect(
      itemDetail(
        item({
          hsn_sac: "9983",
          item_kind: "SERVICE",
          tax_category: "services",
          inv_item_id: null,
        }),
      ),
    ).toBe("WID-1 · SAC 9983 · services");
    expect(itemDetail(item({ hsn_sac: "8471", inv_item_id: "s1" }))).toBe(
      "WID-1 · HSN 8471 · In stock",
    );
  });
});
