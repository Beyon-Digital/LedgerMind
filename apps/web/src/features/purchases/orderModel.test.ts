import fc from "fast-check";
import { describe, expect, it } from "vitest";

import { OutcomeUnknownError } from "../inventory/errors";
import type { ItemChoice } from "../suite/ItemPicker";
import type { CatalogItem } from "../suite/api";
import { orderRefusal } from "./errors";
import {
  blankLine,
  billingProgress,
  cancelConsequence,
  eventLabel,
  hasErrors,
  isStockTracked,
  lifecycleView,
  lineAmount,
  orderActions,
  orderName,
  orderTotal,
  priceText,
  receiptProgress,
  toOrderInput,
  validateLine,
  validateOrder,
  withItem,
  type LineValues,
  type OrderValues,
} from "./orderModel";
import type { PoLifecycle } from "./purchasesApi";

const item = (over: Partial<CatalogItem> = {}): ItemChoice => {
  const catalog: CatalogItem = {
    catalog_item_id: "c-1",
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
  };
  return { id: catalog.catalog_item_id, label: catalog.label, item: catalog };
};

const line = (over: Partial<LineValues> = {}): LineValues => ({
  ...blankLine(1),
  description: "Widgets",
  quantity: "10",
  unitPrice: "2.50",
  account: { id: "acc-1", label: "Office supplies" },
  ...over,
});

const order = (over: Partial<OrderValues> = {}): OrderValues => ({
  vendor: { id: "v-1", label: "Acme Supplies" },
  currency: "EUR",
  reference: "",
  lines: [line()],
  ...over,
});

describe("status in words", () => {
  const ALL: PoLifecycle[] = [
    "DRAFT",
    "SUBMITTED",
    "APPROVED",
    "REJECTED",
    "PARTIALLY_RECEIVED",
    "RECEIVED",
    "CLOSED",
    "CANCELLED",
  ];

  it("gives every status a label, an icon name and a sentence, never the raw code", () => {
    for (const lifecycle of ALL) {
      const view = lifecycleView(lifecycle);
      expect(view.label).not.toMatch(/_|[A-Z]{3}/);
      expect(view.summary.length).toBeGreaterThan(10);
      expect(view.icon).toBeTruthy();
    }
  });

  it("colours only clearly good or bad states", () => {
    expect(lifecycleView("REJECTED").tone).toBe("danger");
    expect(lifecycleView("RECEIVED").tone).toBe("success");
    expect(lifecycleView("DRAFT").tone).toBe("neutral");
    expect(lifecycleView("SUBMITTED").tone).toBe("neutral");
    expect(lifecycleView("CANCELLED").tone).toBe("neutral");
  });

  it("offers exactly the actions the server allows", () => {
    const none = { submit: null, decide: false, cancel: false, receive: false, returnGoods: false };
    expect(orderActions("DRAFT")).toEqual({
      ...none,
      submit: "Submit for approval",
      cancel: true,
    });
    expect(orderActions("SUBMITTED")).toEqual({ ...none, decide: true, cancel: true });
    expect(orderActions("REJECTED")).toEqual({ ...none, submit: "Submit again" });
    expect(orderActions("APPROVED")).toEqual({ ...none, cancel: true, receive: true });
    expect(orderActions("PARTIALLY_RECEIVED")).toEqual({
      ...none,
      cancel: true,
      receive: true,
      returnGoods: true,
    });
    expect(orderActions("RECEIVED")).toEqual({ ...none, returnGoods: true });
    for (const done of ["CLOSED", "CANCELLED"] as const) {
      expect(orderActions(done)).toEqual(none);
    }
  });

  it("says what cancelling does for a part-received order and for one with nothing received", () => {
    expect(cancelConsequence("PARTIALLY_RECEIVED")).toMatch(/already been received stays received/);
    expect(cancelConsequence("DRAFT")).toMatch(/Nothing has been received/);
  });

  it("names history events and falls back to a plain word", () => {
    expect(eventLabel("SUBMITTED")).toBe("Submitted for approval");
    expect(eventLabel("TOLERANCE_FLAGGED")).toMatch(/Over-receipt/);
    expect(eventLabel("SOMETHING_NEW")).toBe("Updated");
  });

  it("names an order by its reference, else its vendor, never an id", () => {
    expect(orderName({ po_ref: "PO-7", vendor_name: "Acme" })).toBe("order PO-7");
    expect(orderName({ po_ref: null, vendor_name: "Acme" })).toBe("order to Acme");
    expect(orderName({ po_ref: null, vendor_name: null })).toBe("this order");
  });
});

describe("progress", () => {
  it("counts receipt progress in lines", () => {
    expect(receiptProgress({ line_count: 3, lines_received: 0 })).toBe("Nothing received yet");
    expect(receiptProgress({ line_count: 3, lines_received: 2 })).toBe("2 of 3 lines received");
    expect(receiptProgress({ line_count: 3, lines_received: 3 })).toBe("All 3 lines received");
    expect(receiptProgress({ line_count: 1, lines_received: 1 })).toBe("Received");
    expect(receiptProgress({ line_count: 1, lines_received: 0 })).toBe("Nothing received yet");
  });

  it("words the billing state", () => {
    expect(billingProgress("NONE")).toBe("Not billed");
    expect(billingProgress("PARTIAL")).toBe("Part billed");
    expect(billingProgress("FULL")).toBe("Billed");
  });
});

describe("unit prices", () => {
  it("shows every digit the server holds with at least two places, rounding nothing", () => {
    expect(priceText("12")).toBe("12.00");
    expect(priceText("2.5")).toBe("2.50");
    expect(priceText("12.34")).toBe("12.34");
    expect(priceText("12.3456")).toBe("12.3456");
    expect(priceText("12.34567891")).toBe("12.34567891");
    expect(priceText("0.00005")).toBe("0.00005");
  });
});

describe("the order form rules", () => {
  it("accepts a complete order", () => {
    expect(hasErrors(validateOrder(order()))).toBe(false);
  });

  it("asks for what is missing, in words", () => {
    const errors = validateOrder(
      order({ vendor: null, currency: null, lines: [line({ description: " " })] }),
    );
    expect(errors.vendor).toBe("Choose a vendor.");
    expect(errors.currency).toBe("Choose a currency.");
    expect(errors.lines[0]?.description).toBe("Describe what you are ordering.");
    expect(validateOrder(order({ lines: [] })).noLines).toBe("Add at least one line.");
  });

  it("checks quantity as an exact decimal above zero with at most eight places", () => {
    expect(validateLine(line({ quantity: "" }))?.quantity).toBe("Enter a quantity.");
    expect(validateLine(line({ quantity: "0" }))?.quantity).toBe("Enter a quantity above zero.");
    expect(validateLine(line({ quantity: "-1" }))?.quantity).toBe(
      "Enter a number such as 12 or 2.5.",
    );
    expect(validateLine(line({ quantity: "1e3" }))?.quantity).toBe(
      "Enter a number such as 12 or 2.5.",
    );
    expect(validateLine(line({ quantity: "1.123456789" }))?.quantity).toBe(
      "Use at most 8 decimal places.",
    );
    expect(validateLine(line({ quantity: "1.12345678" }))).toBeUndefined();
    expect(validateLine(line({ quantity: "2.50" }))).toBeUndefined();
  });

  it("checks the unit price as money: not negative, at most four places, zero allowed", () => {
    expect(validateLine(line({ unitPrice: "" }))?.unitPrice).toBe("Enter a unit price.");
    expect(validateLine(line({ unitPrice: "12.34567" }))?.unitPrice).toBe(
      "Use at most 4 decimal places.",
    );
    expect(validateLine(line({ unitPrice: "-1" }))?.unitPrice).toBe(
      "Enter a price such as 12 or 12.50.",
    );
    expect(validateLine(line({ unitPrice: "0" }))).toBeUndefined();
    expect(validateLine(line({ unitPrice: "12.3456" }))).toBeUndefined();
  });

  it("allows an empty tolerance and checks a filled one from 0 to 100", () => {
    expect(validateLine(line({ tolerance: "" }))).toBeUndefined();
    expect(validateLine(line({ tolerance: "5" }))).toBeUndefined();
    expect(validateLine(line({ tolerance: "100" }))).toBeUndefined();
    expect(validateLine(line({ tolerance: "100.0001" }))?.tolerance).toBe("Use 100 or less.");
    expect(validateLine(line({ tolerance: "-1" }))?.tolerance).toMatch(/percentage/);
  });

  it("requires an account on a line that is not tracked in stock, and none on one that is", () => {
    expect(validateLine(line({ account: null }))?.account).toBe(
      "Choose the account this cost belongs to.",
    );
    const stocked = withItem(line({ account: null }), item({ inv_item_id: "inv-1" }));
    expect(isStockTracked(stocked)).toBe(true);
    expect(validateLine(stocked)).toBeUndefined();
    // A service or a good that is not stock-linked still needs one.
    const service = withItem(line({ account: null }), item({ item_kind: "SERVICE" }));
    expect(isStockTracked(service)).toBe(false);
    expect(validateLine(service)?.account).toBeTruthy();
  });

  it("fills description, unit and type from an item only where the person typed nothing", () => {
    const blank = withItem(
      blankLine(1),
      item({ label: "Cable", uom_code: "M", item_kind: "SERVICE" }),
    );
    expect(blank).toMatchObject({ description: "Cable", uom: "M", kind: "SERVICE" });
    const typed = withItem(line({ description: "My words", uom: "BOX" }), item());
    expect(typed).toMatchObject({ description: "My words", uom: "BOX" });
    expect(withItem(typed, null).item).toBeNull();
  });

  it("drops the account when an item tracked in stock is chosen", () => {
    const tracked = withItem(line(), item({ inv_item_id: "inv-1" }));
    expect(tracked.account).toBeNull();
    expect(withItem(line(), item()).account).toEqual({ id: "acc-1", label: "Office supplies" });
  });

  it("builds the command payload exactly as the server decodes it", () => {
    const stocked = withItem(
      line({
        rowId: 2,
        description: "  Widgets  ",
        quantity: " 10 ",
        unitPrice: "2.50",
        tolerance: "5",
      }),
      item({ inv_item_id: "inv-1" }),
    );
    const input = toOrderInput(
      order({ reference: " PO-1 ", lines: [stocked, line({ kind: "SERVICE", uom: "" })] }),
      "book-1",
    );
    expect(input).toEqual({
      book_id: "book-1",
      party_id: "v-1",
      currency: "EUR",
      po_ref: "PO-1",
      lines: [
        {
          line_kind: "GOODS",
          description: "Widgets",
          catalog_item_id: "c-1",
          uom_code: "EA",
          ordered_qty: "10",
          unit_price: "2.50",
          over_tolerance_pct: "5",
          account_id: null,
        },
        {
          line_kind: "SERVICE",
          description: "Widgets",
          catalog_item_id: null,
          uom_code: null,
          ordered_qty: "10",
          unit_price: "2.50",
          over_tolerance_pct: "0",
          account_id: "acc-1",
        },
      ],
    });
    expect(toOrderInput(order(), "book-1").po_ref).toBeNull();
  });
});

describe("totals", () => {
  it("rounds each line to four places, halves to even, as the server does", () => {
    // 0.5 x 0.0001 = 0.00005 -> 0.0000 (even); 1.5 x 0.0001 = 0.00015 -> 0.0002 (even).
    expect(orderTotal([{ quantity: "0.5", unitPrice: "0.0001" }])).toBe("0.0000");
    expect(orderTotal([{ quantity: "1.5", unitPrice: "0.0001" }])).toBe("0.0002");
    expect(orderTotal([{ quantity: "10", unitPrice: "2.50" }])).toBe("25.0000");
  });

  it("is blank while any line cannot be read", () => {
    expect(orderTotal([{ quantity: "10", unitPrice: "" }])).toBeNull();
    expect(orderTotal([{ quantity: "abc", unitPrice: "1" }])).toBeNull();
    expect(lineAmount({ quantity: "0", unitPrice: "1" })).toBeNull();
  });

  it("sums exact line amounts whatever their order (property)", () => {
    const qty = fc
      .tuple(fc.integer({ min: 1, max: 99999 }), fc.integer({ min: 0, max: 8 }))
      .map(([n, places]) => (n / 10 ** places).toFixed(places));
    const price = fc
      .tuple(fc.integer({ min: 0, max: 9999999 }), fc.integer({ min: 0, max: 4 }))
      .map(([n, places]) => (n / 10 ** places).toFixed(places));
    const lines = fc.array(fc.record({ quantity: qty, unitPrice: price }), {
      minLength: 1,
      maxLength: 6,
    });
    fc.assert(
      fc.property(lines, (all) => {
        const total = orderTotal(all);
        expect(total).not.toBeNull();
        expect(total).toBe(orderTotal([...all].reverse()));
        // Exact: the total has four places and no binary float error.
        expect(total).toMatch(/^\d+\.\d{4}$/);
        const each = all.map((l) => lineAmount(l));
        expect(each.every((e) => e !== null)).toBe(true);
      }),
      { numRuns: 200 },
    );
  });
});

describe("refusals in words", () => {
  const ID = "3f2a9c1e-7b64-4d08-9a15-0c2e6f8b1d47";
  const say = (reason: string) => orderRefusal(new Error(reason), "fallback");

  it("says each order refusal with what to do, never the code", () => {
    expect(say("command:party_not_vendor")).toMatch(/not set up as a vendor/);
    expect(say("command:submit_requires_draft:APPROVED")).toMatch(/draft or a rejected order/);
    expect(say("command:cancel_not_permitted:CLOSED")).toMatch(/can no longer be cancelled/);
    expect(say("command:decide_requires_submitted:DRAFT")).toMatch(/not waiting for approval/);
    expect(say("command:self_approval")).toMatch(/someone else has to approve/);
    expect(say("command:not_an_approver")).toMatch(/not one of the approvers/);
    expect(say("capability:bill:draft")).toMatch(/permission/);
    for (const code of ["party_not_vendor", "submit_requires_draft", "self_approval"]) {
      expect(say(`command:${code}`)).not.toContain(code);
    }
  });

  it("tells a reused reference from an order that cannot be found", () => {
    expect(say("command:proc_purchase_orders:PO-1")).toMatch(/reference already exists/);
    expect(say(`command:proc_purchase_orders:${ID}`)).toMatch(/could not be found/);
  });

  it("explains an outcome it could not learn, and falls back for the unknown", () => {
    expect(orderRefusal(new OutcomeUnknownError(new Error("net")), "x")).toMatch(
      /recorded once, not twice/,
    );
    expect(say("command:something_new")).toBe("fallback");
    expect(orderRefusal(undefined, "fallback")).toBe("fallback");
  });
});
