import fc from "fast-check";
import { describe, expect, it } from "vitest";

import type { CatalogItem } from "../suite/api";
import { formatQty, parseDec } from "./decimal";
import type { ReorderLine } from "./turnaroundApi";
import {
  BUCKET_NAMES,
  NOT_ENOUGH_ACTIVITY,
  PERIODS,
  blankRule,
  bucketName,
  cycleSentence,
  daysOnHandText,
  daysText,
  exceptionSentence,
  hasRuleErrors,
  leadTimeText,
  periodRange,
  projectionSentence,
  reorderPrefill,
  ruleSentence,
  suggestionText,
  toRuleInput,
  turnsText,
  validateRule,
  valuesOf,
  type Period,
} from "./turnaroundModel";

const ITEM = "11111111-1111-4111-8111-111111111111";
const WAREHOUSE = "22222222-2222-4222-8222-222222222222";
const VENDOR = "33333333-3333-4333-8333-333333333333";

const line = (over: Partial<ReorderLine> = {}): ReorderLine => ({
  item_id: ITEM,
  sku: "WID-1",
  item_name: "Widget",
  warehouse_id: WAREHOUSE,
  warehouse_code: "MAIN",
  warehouse_name: "Main warehouse",
  uom: "EA",
  reorder_point: "10",
  reorder_qty: "24",
  lead_time_days: 7,
  rule_version: 3,
  preferred_vendor_party_id: VENDOR,
  vendor_name: "Acme Supplies",
  on_hand: "20",
  reserved: "3",
  on_order: "5",
  open_demand: "10",
  projected: "12",
  due: false,
  suggested_qty: null,
  last_price: "12.5000",
  currency: "EUR",
  price_po_ref: "PO-1",
  ...over,
});

const catalog: CatalogItem = {
  catalog_item_id: "44444444-4444-4444-8444-444444444444",
  sku: "WID-1",
  label: "Widget",
  description: "",
  item_kind: "GOOD",
  uom_code: "EA",
  status: "ACTIVE",
  row_version: 1,
  hsn_sac: null,
  tax_category: null,
  inv_item_id: ITEM,
  stock_name: "Widget",
  prices: [],
};

describe("date ranges", () => {
  it("ends today and holds exactly the days of the period", () => {
    const today = new Date("2026-06-30T13:45:00Z");
    expect(periodRange("30", today)).toEqual({ from: "2026-06-01", to: "2026-06-30" });
    expect(periodRange("90", today)).toEqual({ from: "2026-04-02", to: "2026-06-30" });
    expect(periodRange("365", today)).toEqual({ from: "2025-07-01", to: "2026-06-30" });
  });

  it("counts whole UTC days whatever the time of day", () => {
    fc.assert(
      fc.property(
        fc.date({ min: new Date("2000-01-01"), max: new Date("2060-01-01") }),
        fc.constantFrom<Period>(...PERIODS.map((p) => p.value)),
        (today, period) => {
          const range = periodRange(period, today);
          const days = PERIODS.find((p) => p.value === period)?.days ?? 0;
          const span = (Date.parse(range.to) - Date.parse(range.from)) / 86_400_000 + 1;
          expect(span).toBe(days);
          expect(range.to).toBe(today.toISOString().slice(0, 10));
        },
      ),
      { numRuns: 200 },
    );
  });
});

describe("the words for each figure", () => {
  it("says a figure that cannot be stated is not enough activity, never zero", () => {
    expect(turnsText(null)).toBe(NOT_ENOUGH_ACTIVITY);
    expect(daysOnHandText(null)).toBe(NOT_ENOUGH_ACTIVITY);
    expect(turnsText("0.32")).toBe("0.32");
    expect(daysOnHandText("46.8")).toBe("46.8 days");
  });

  it("reads days without a trailing .0 and one day in the singular", () => {
    expect(daysText("8.0")).toBe("8 days");
    expect(daysText("1.0")).toBe("1 day");
    expect(daysText("1")).toBe("1 day");
    expect(daysText("8.8")).toBe("8.8 days");
    expect(daysText("0.0")).toBe("0 days");
  });

  it("says the declared lead time as one value, a span or not set", () => {
    expect(leadTimeText(null, null)).toBe("Not set");
    expect(leadTimeText(7, 7)).toBe("7 days");
    expect(leadTimeText(1, 1)).toBe("1 day");
    expect(leadTimeText(7, 10)).toBe("7 to 10 days");
  });

  it("sums a cycle up in one sentence", () => {
    expect(
      cycleSentence({ count: 4, average_days: "8.8", median_days: "7.0", slowest_days: 19 }),
    ).toBe("4 lines, 8.8 days on average, 7 days at the median, slowest 19 days");
    expect(
      cycleSentence({ count: 1, average_days: "2.0", median_days: "2.0", slowest_days: 2 }),
    ).toBe("1 line, 2 days on average, 2 days at the median, slowest 2 days");
  });

  it("names the five age buckets in words", () => {
    expect(BUCKET_NAMES).toHaveLength(5);
    expect(bucketName(0)).toBe("0 to 30 days");
    expect(bucketName(4)).toBe("Over 180 days");
    expect(bucketName(9)).toBe("Older");
  });
});

describe("the reorder list", () => {
  it("reads a suggestion and how it was reached in plain words", () => {
    const due = line({ due: true, suggested_qty: "24.00000000", projected: "-2" });
    expect(suggestionText(due)).toBe("Order 24 EA");
    expect(suggestionText(line())).toBe("Nothing to order");
    expect(projectionSentence(line())).toBe(
      "20 on hand, less 3 reserved, plus 5 on order, less 10 promised to customers.",
    );
    expect(projectionSentence(line({ reserved: "0", on_order: "0", open_demand: "0" }))).toBe(
      "20 on hand.",
    );
    expect(ruleSentence(line())).toBe(
      "Reorder at or below 10 EA, 24 EA at a time from Acme Supplies. Lead time 7 days.",
    );
    expect(ruleSentence(line({ vendor_name: null, preferred_vendor_party_id: null }))).toBe(
      "Reorder at or below 10 EA, 24 EA at a time. Lead time 7 days.",
    );
  });

  it("tells what to do about a rule that cannot be judged", () => {
    const sentence = exceptionSentence({
      item_id: ITEM,
      sku: "WID-1",
      item_name: "Widget",
      warehouse_id: WAREHOUSE,
      warehouse_code: "MAIN",
      warehouse_name: "Main warehouse",
      reason: "unit_not_convertible",
      units: ["PALLET", "CRATE"],
    });
    expect(sentence).toContain("PALLET, CRATE");
    expect(sentence).toContain("conversion");
    expect(sentence).not.toMatch(/[0-9a-f]{8}-/);
  });
});

describe("the reorder rule form", () => {
  const valid = {
    ...blankRule(WAREHOUSE),
    point: "10",
    qty: "24",
    lead: "7",
  };

  it("accepts a valid rule and nothing else needs saying", () => {
    expect(hasRuleErrors(validateRule(valid, true))).toBe(false);
    expect(hasRuleErrors(validateRule({ ...valid, point: "0", lead: "0" }, true))).toBe(false);
    expect(hasRuleErrors(validateRule({ ...valid, lead: "365", qty: "0.00000001" }, true))).toBe(
      false,
    );
  });

  it("says what is wrong with each field", () => {
    const errors = validateRule(blankRule(), true);
    expect(errors.warehouse).toBe("Choose a warehouse.");
    expect(errors.point).toBe("Enter a reorder point.");
    expect(errors.qty).toBe("Enter a reorder quantity.");
    // The lead time starts at zero days, which is valid.
    expect(errors.lead).toBeUndefined();
    expect(validateRule({ ...valid, point: "-1" }, false).point).toBe(
      "Enter a number such as 10 or 2.5.",
    );
    expect(validateRule({ ...valid, qty: "0" }, false).qty).toBe(
      "Enter a reorder quantity above zero.",
    );
    expect(validateRule({ ...valid, qty: "1.123456789" }, false).qty).toBe(
      "Use at most 8 decimal places.",
    );
    expect(validateRule({ ...valid, lead: "366" }, false).lead).toBe(
      "Enter whole days from 0 to 365.",
    );
    expect(validateRule({ ...valid, lead: "2.5" }, false).lead).toBe(
      "Enter whole days from 0 to 365.",
    );
    expect(validateRule({ ...valid, lead: "" }, false).lead).toBe(
      "Enter whole days from 0 to 365.",
    );
    // A change keeps its warehouse, so none is asked for.
    expect(validateRule({ ...valid, warehouseId: "" }, false).warehouse).toBeUndefined();
  });

  it("builds the command payload with exact decimal text and the version read", () => {
    expect(
      toRuleInput(
        { ...valid, point: " 10.50 ", qty: "24.000", vendor: { id: VENDOR, label: "Acme" } },
        ITEM,
        3,
      ),
    ).toEqual({
      item_id: ITEM,
      warehouse_id: WAREHOUSE,
      expected_version: 3,
      reorder_point: "10.5",
      reorder_qty: "24",
      lead_time_days: 7,
      preferred_vendor_party_id: VENDOR,
    });
    expect(toRuleInput(valid, ITEM, 0).preferred_vendor_party_id).toBeNull();
  });

  it("a valid rule round-trips through the form exactly, whatever its digits", () => {
    const quantity = fc
      .tuple(fc.bigInt({ min: 0n, max: 10n ** 12n }), fc.integer({ min: 0, max: 8 }))
      .map(([units, places]) => {
        const digits = units.toString().padStart(places + 1, "0");
        const cut = digits.length - places;
        return places === 0 ? digits : `${digits.slice(0, cut)}.${digits.slice(cut)}`;
      });
    fc.assert(
      fc.property(quantity, quantity, fc.integer({ min: 0, max: 365 }), (point, qty, lead) => {
        const reorderQty = parseDec(qty, 8);
        fc.pre(reorderQty !== null && reorderQty.units > 0n);
        const values = { ...valid, point, qty, lead: String(lead) };
        expect(hasRuleErrors(validateRule(values, true))).toBe(false);
        const input = toRuleInput(values, ITEM, 0);
        // What is sent is the same number, written without trailing zeros.
        const sent = parseDec(input.reorder_point ?? "", 8);
        const typed = parseDec(point, 8);
        expect(sent && typed && formatQty(sent) === formatQty(typed)).toBe(true);
        expect(input.reorder_point).toBe(formatQty(typed as NonNullable<typeof typed>));
        expect(input.lead_time_days).toBe(lead);
      }),
      { numRuns: 200 },
    );
  });

  it("fills the form from the rule being changed", () => {
    const values = valuesOf(line({ reorder_point: "10.50000000", reorder_qty: "24.00000000" }));
    expect(values).toEqual({
      warehouseId: WAREHOUSE,
      point: "10.5",
      qty: "24",
      lead: "7",
      vendor: { id: VENDOR, label: "Acme Supplies" },
    });
    expect(
      valuesOf(line({ preferred_vendor_party_id: null, vendor_name: null })).vendor,
    ).toBeNull();
  });
});

describe("the purchase order a suggestion prefills", () => {
  it("starts from the preferred vendor, the item, the suggested quantity and the approved price", () => {
    const due = line({ due: true, suggested_qty: "24", projected: "-2" });
    const prefill = reorderPrefill(due, catalog);
    expect(prefill.vendor).toEqual({ id: VENDOR, label: "Acme Supplies" });
    expect(prefill.currency).toBe("EUR");
    expect(prefill.line).toMatchObject({
      kind: "GOODS",
      description: "Widget",
      uom: "EA",
      quantity: "24",
      unitPrice: "12.5",
      account: null,
    });
    expect(prefill.line.item?.id).toBe(catalog.catalog_item_id);
    expect(prefill.note).toContain("Widget at Main warehouse");
  });

  it("leaves the price and the vendor for the person when there are none", () => {
    const prefill = reorderPrefill(
      line({
        due: true,
        suggested_qty: "6",
        last_price: null,
        currency: null,
        preferred_vendor_party_id: null,
        vendor_name: null,
      }),
      catalog,
    );
    expect(prefill.vendor).toBeNull();
    expect(prefill.currency).toBeNull();
    expect(prefill.line.unitPrice).toBe("");
    expect(prefill.line.quantity).toBe("6");
  });
});
