import fc from "fast-check";
import { describe, expect, it } from "vitest";

import { OutcomeUnknownError } from "../inventory/errors";
import type { ItemChoice } from "../suite/ItemPicker";
import type { CatalogItem } from "../suite/api";
import { isReservationMismatch, salesRefusal } from "./errors";
import type { DeliveryLineRow, DeliveryResult, InvoiceStockLine, SalesLineRow } from "./salesApi";
import {
  blankLine,
  cancelConsequence,
  closeConsequence,
  deliveredSentence,
  deliveryChecks,
  deliveryLines,
  deliveryProgress,
  deliveryRows,
  deliveryTitle,
  hasErrors,
  hasInvoiceable,
  holdsNothing,
  lifecycleView,
  lineAmount,
  lineValuesOf,
  orderActions,
  orderLabel,
  orderName,
  orderTotal,
  quantityChecks,
  chosenRows,
  reservedIn,
  returnRows,
  stateAfter,
  toOrderInput,
  validateLine,
  validateOrder,
  withItem,
  type LineValues,
  type OrderValues,
} from "./salesModel";

const catalog = (over: Partial<CatalogItem> = {}): ItemChoice => {
  const item: CatalogItem = {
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
    prices: [{ currency: "EUR", unit_price: "19.99" }],
    ...over,
  };
  return { id: item.catalog_item_id, label: item.label, item };
};

const sold = (over: Partial<LineValues> = {}): LineValues => ({
  ...blankLine(1),
  description: "Widgets",
  quantity: "10",
  unitPrice: "2.50",
  ...over,
});

const form = (over: Partial<OrderValues> = {}): OrderValues => ({
  customer: { id: "p-1", label: "Northwind" },
  orderDate: "2026-06-10",
  requestedDate: "",
  reference: "",
  warehouse: null,
  reserveStock: false,
  memo: "",
  lines: [sold()],
  ...over,
});

const row = (over: Partial<SalesLineRow> = {}): SalesLineRow => ({
  sales_line_id: "sl-1",
  seq: 1,
  catalog_item_id: "c-1",
  item_sku: "WID-1",
  item_name: "Widget",
  stock_linked: true,
  inv_item_id: "i-1",
  description: "Widgets",
  uom_code: "EA",
  ordered_qty: "10",
  base_qty_per_uom: "1",
  unit_price: "2.5",
  discount_percent: "0",
  tax_code: null,
  extended_amount: "25.0000",
  delivered_qty: "0",
  returned_qty: "0",
  cancelled_qty: "0",
  net_delivered: "0",
  outstanding: "10",
  reservation_id: null,
  reservation_state: null,
  reserved_qty: "0",
  invoiced_qty: "0",
  invoiceable_qty: "0",
  ...over,
});

describe("status and progress", () => {
  it("says what every status means, in words", () => {
    const labels = (
      ["DRAFT", "CONFIRMED", "PARTIALLY_DELIVERED", "DELIVERED", "CLOSED", "CANCELLED"] as const
    ).map((s) => lifecycleView(s).label);
    expect(labels).toEqual([
      "Draft",
      "Confirmed",
      "Part delivered",
      "Delivered",
      "Closed",
      "Cancelled",
    ]);
  });

  it("counts delivery in lines and never claims what a draft or a cancelled order lacks", () => {
    const base = { line_count: 3, lines_delivered: 0 };
    expect(deliveryProgress({ ...base, lifecycle: "DRAFT" })).toBe("Not confirmed");
    expect(deliveryProgress({ ...base, lifecycle: "CANCELLED" })).toBe("Nothing delivered");
    expect(deliveryProgress({ ...base, lifecycle: "CONFIRMED" })).toBe("Nothing delivered yet");
    expect(
      deliveryProgress({ lifecycle: "PARTIALLY_DELIVERED", line_count: 3, lines_delivered: 1 }),
    ).toBe("1 of 3 lines delivered");
    expect(deliveryProgress({ lifecycle: "DELIVERED", line_count: 3, lines_delivered: 3 })).toBe(
      "All 3 lines delivered",
    );
    expect(deliveryProgress({ lifecycle: "DELIVERED", line_count: 1, lines_delivered: 1 })).toBe(
      "Delivered",
    );
  });

  it("names an order by its number, then its reference, then its customer, never an id", () => {
    expect(orderName({ order_number: "SO-000004", order_ref: "R-1", customer_name: "N" })).toBe(
      "order SO-000004",
    );
    expect(orderName({ order_number: null, order_ref: "R-1", customer_name: "N" })).toBe(
      "order R-1",
    );
    expect(orderName({ order_number: null, order_ref: null, customer_name: "Northwind" })).toBe(
      "order for Northwind",
    );
    expect(orderName({ order_number: null, order_ref: null, customer_name: null })).toBe(
      "this order",
    );
    expect(orderLabel({ order_number: "SO-1", order_ref: null })).toBe("Order SO-1");
    expect(orderLabel({ order_number: null, order_ref: null })).toBe("The order");
  });

  it("names a delivery document by its kind and reference", () => {
    expect(deliveryTitle({ doc_kind: "DELIVERY", delivery_ref: "SO-1-D1" })).toBe(
      "Delivery SO-1-D1",
    );
    expect(deliveryTitle({ doc_kind: "RETURN", delivery_ref: "SO-1-R1" })).toBe("Return SO-1-R1");
  });
});

describe("the actions an order offers", () => {
  const open = [row()];
  const held = [
    row({ delivered_qty: "10", net_delivered: "10", outstanding: "0", invoiceable_qty: "10" }),
  ];
  const part = [
    row({ delivered_qty: "4", net_delivered: "4", outstanding: "6", invoiceable_qty: "0" }),
  ];

  it("offers confirm and edit on a draft, with cancel as the only way out", () => {
    expect(orderActions("DRAFT", open)).toEqual({
      confirm: true,
      edit: true,
      deliver: false,
      invoice: false,
      cancel: true,
      close: null,
    });
  });

  it("offers delivery on a confirmed order, and cancel only while the customer holds nothing", () => {
    const confirmed = orderActions("CONFIRMED", open);
    expect(confirmed).toMatchObject({ deliver: true, cancel: true, close: null, invoice: false });
    // Delivered and fully returned leaves nothing held, so cancelling stays possible.
    const returned = [row({ delivered_qty: "4", returned_qty: "4", net_delivered: "0" })];
    expect(orderActions("CONFIRMED", returned).cancel).toBe(true);
    expect(orderActions("CONFIRMED", part).cancel).toBe(false);
  });

  it("offers close short and an invoice on a part-delivered order", () => {
    const withInvoice = [
      row({ delivered_qty: "4", net_delivered: "4", outstanding: "6", invoiceable_qty: "4" }),
    ];
    expect(orderActions("PARTIALLY_DELIVERED", withInvoice)).toEqual({
      confirm: false,
      edit: false,
      deliver: true,
      invoice: true,
      cancel: false,
      close: "Close short",
    });
  });

  it("offers an invoice and Close order on a delivered order, and nothing to deliver", () => {
    expect(orderActions("DELIVERED", held)).toMatchObject({
      deliver: false,
      invoice: true,
      close: "Close order",
      cancel: false,
    });
  });

  it("offers an invoice on a closed order that has something unbilled, and nothing else", () => {
    expect(orderActions("CLOSED", held)).toEqual({
      confirm: false,
      edit: false,
      deliver: false,
      invoice: true,
      cancel: false,
      close: null,
    });
    expect(orderActions("CANCELLED", held)).toMatchObject({ invoice: false, deliver: false });
  });

  it("works out what the lines hold", () => {
    expect(holdsNothing(open)).toBe(true);
    expect(holdsNothing(part)).toBe(false);
    expect(hasInvoiceable(part)).toBe(false);
    expect(hasInvoiceable(held)).toBe(true);
  });

  it("tells what cancelling and closing do before they are confirmed", () => {
    expect(cancelConsequence("DRAFT")).toMatch(/cannot be reopened/);
    expect(cancelConsequence("CONFIRMED")).toMatch(/Stock reserved for it is released/);
    expect(
      closeConsequence("PARTIALLY_DELIVERED", [row({ outstanding: "6", uom_code: "BOX" })]),
    ).toBe(
      "What has not been delivered (6 BOX of Widgets) is cancelled and cannot be delivered later. Stock reserved for it is released. What was delivered stays delivered.",
    );
    expect(closeConsequence("DELIVERED", [row({ outstanding: "0" })])).toMatch(
      /Nothing is left to deliver/,
    );
  });
});

describe("delivering an order", () => {
  const lines = [
    row({ sales_line_id: "a", description: "Widgets", outstanding: "10" }),
    row({
      sales_line_id: "b",
      seq: 2,
      description: "Cable",
      inv_item_id: null,
      stock_linked: false,
      uom_code: null,
      outstanding: "5.5",
    }),
    row({ sales_line_id: "c", seq: 3, description: "Done", outstanding: "0" }),
  ];

  it("offers a box for each line with something outstanding and the exact figure as help", () => {
    const rows = deliveryRows(lines);
    expect(rows.map((r) => r.label)).toEqual(["Widgets", "Cable"]);
    expect(rows[0]?.help).toBe("10 EA still to deliver. Leave it empty to deliver none of it.");
    expect(rows[1]?.help).toBe("5.5 still to deliver. Leave it empty to deliver none of it.");
    expect(rows[0]?.over("10")).toBe("Only 10 is left to deliver.");
  });

  it("takes only the lines with a quantity and puts the location on stock lines alone", () => {
    const rows = deliveryRows(lines);
    const chosen = chosenRows(rows, { a: "4.25", b: "1" });
    expect(deliveryLines(chosen, lines, "loc-1")).toEqual([
      { sales_line_id: "a", qty: "4.25", location_id: "loc-1" },
      { sales_line_id: "b", qty: "1", location_id: null },
    ]);
    expect(chosenRows(rows, { a: "", b: "0" })).toEqual([]);
  });

  it("checks a quantity above what is left, a wrong number and an empty form", () => {
    const rows = deliveryRows(lines);
    expect(quantityChecks(rows, {}).lines).toBe("Enter a quantity for at least one line.");
    expect(quantityChecks(rows, { a: "11" }).quantities).toBe("Fix the quantities marked above.");
    expect(quantityChecks(rows, { a: "x" }).quantities).toBe("Fix the quantities marked above.");
    expect(quantityChecks(rows, { a: "10", b: "5.5" })).toEqual({ lines: null, quantities: null });
  });

  it("finds the reservations a delivery draws on", () => {
    const reserved = [
      row({ sales_line_id: "a", reservation_state: "ACTIVE", reserved_qty: "10" }),
      row({ sales_line_id: "b", seq: 2, reservation_state: "RELEASED", reserved_qty: "0" }),
    ];
    expect(reservedIn(reserved, { a: "3", b: "3" }).map((l) => l.sales_line_id)).toEqual(["a"]);
    expect(reservedIn(reserved, { a: "", b: "3" })).toEqual([]);
  });

  it("makes a reservation at another place the person's decision before sending", () => {
    const base = {
      reference: "",
      warehouse: "w-1",
      needsWarehouse: true,
      rows: deliveryRows(lines),
      entries: { a: "1" },
    };
    expect(deliveryChecks({ ...base, mismatch: true, resolution: null }).resolution).toBe(
      "Choose what happens to the reservation.",
    );
    expect(
      deliveryChecks({ ...base, mismatch: true, resolution: "release" }).resolution,
    ).toBeNull();
    expect(deliveryChecks({ ...base, mismatch: false, resolution: null }).resolution).toBeNull();
    expect(
      deliveryChecks({ ...base, warehouse: null, mismatch: false, resolution: null }).warehouse,
    ).toBe("Choose the warehouse to deliver from.");
    expect(
      deliveryChecks({ ...base, reference: "x".repeat(128), mismatch: false, resolution: null })
        .reference,
    ).toBe("Use up to 127 characters.");
  });

  it("says what was recorded from the server's own result", () => {
    const result = (over: Partial<DeliveryResult> = {}): DeliveryResult => ({
      deliveryRef: "SO-000001-D1",
      lines: 2,
      values: ["30.0000", "0.1250"],
      released: 0,
      deduplicated: false,
      ...over,
    });
    expect(deliveredSentence(result(), "delivery")).toBe(
      "Delivery SO-000001-D1 recorded: 2 lines. Cost of goods sold of 30.1250 was posted.",
    );
    expect(deliveredSentence(result({ lines: 1, values: [], released: 1 }), "delivery")).toBe(
      "Delivery SO-000001-D1 recorded: 1 line. 1 reservation was released.",
    );
    expect(deliveredSentence(result({ deliveryRef: "SO-000001-R1" }), "return")).toBe(
      "Return SO-000001-R1 recorded: 2 lines. Cost of goods sold of 30.1250 was reversed.",
    );
    expect(deliveredSentence(result({ deduplicated: true }), "delivery")).toBe(
      "SO-000001-D1 was already recorded, so nothing was added.",
    );
  });
});

describe("returning a delivery", () => {
  const delivered = (over: Partial<DeliveryLineRow>): DeliveryLineRow => ({
    delivery_line_id: "dl-1",
    seq: 1,
    sales_line_id: "sl-1",
    order_line_seq: 1,
    description: "Widgets",
    uom_code: "EA",
    item_sku: "WID-1",
    item_name: "Widget",
    inv_item_id: "i-1",
    location_code: "MAIN",
    location_id: "loc-1",
    qty: "5",
    base_qty: "5",
    value: "50.0000",
    returns_delivery_line_id: null,
    returned_qty: "0",
    returned_value: "0.0000",
    ...over,
  });

  it("offers each delivery line with what is left to bring back, and none that is back", () => {
    const rows = returnRows([
      delivered({}),
      delivered({ delivery_line_id: "dl-2", description: "Cable", qty: "3", returned_qty: "3" }),
      delivered({
        delivery_line_id: "dl-3",
        description: "Boxes",
        qty: "2",
        returned_qty: "0.5",
        uom_code: "BOX",
      }),
    ]);
    expect(rows.map((r) => r.label)).toEqual(["Widgets", "Boxes"]);
    expect(rows[1]?.help).toBe("1.5 BOX can come back. Leave it empty to return none of it.");
    expect(rows[1]?.over("1.5")).toBe("Only 1.5 can come back.");
  });

  it("names a line of an invoice's delivery from its item when it has no description", () => {
    const rows = returnRows([delivered({ description: null })]);
    expect(rows[0]?.label).toBe("Widget");
  });
});

describe("delivering an invoice", () => {
  const stock = (over: Partial<InvoiceStockLine>): InvoiceStockLine => ({
    line_id: "il-1",
    ordinal: 1,
    description: "Widgets",
    uom_code: "EA",
    item_sku: "WID-1",
    item_name: "Widget",
    quantity: "5",
    delivered_qty: "0",
    returned_qty: "0",
    to_deliver: "5",
    ...over,
  });

  it("derives the state from gross delivered quantity, as the server does", () => {
    const lines = [
      stock({}),
      stock({ line_id: "il-2", ordinal: 2, quantity: "2", to_deliver: "2" }),
    ];
    expect(stateAfter(lines, { "il-1": "5", "il-2": "2" })).toBe("FULFILLED");
    expect(stateAfter(lines, { "il-1": "5" })).toBe("PARTIAL");
    expect(stateAfter(lines, { "il-1": "4.99999999", "il-2": "2" })).toBe("PARTIAL");
    // What an earlier delivery brought counts, and a return never reopens it.
    const earlier = [stock({ delivered_qty: "3", returned_qty: "3", to_deliver: "2" })];
    expect(stateAfter(earlier, { "il-1": "2" })).toBe("FULFILLED");
  });
});

describe("the order form", () => {
  it("starts from a blank line of one unit, and fills an item's own words and price", () => {
    const line = withItem(blankLine(3), catalog({ inv_item_id: "i-9" }), "EUR");
    expect(line).toMatchObject({
      description: "Widget",
      uom: "EA",
      unitPrice: "19.99",
      stock: true,
      quantity: "1",
    });
  });

  it("keeps what the person typed over the item's, and takes the price of the order's currency", () => {
    const typed = sold({ description: "Mine", uom: "BOX", unitPrice: "3" });
    expect(withItem(typed, catalog(), "EUR")).toMatchObject({
      description: "Mine",
      uom: "BOX",
      unitPrice: "3",
    });
    expect(withItem(blankLine(1), catalog(), "USD").unitPrice).toBe("");
    expect(withItem(sold({ item: catalog(), stock: true }), null, "EUR")).toMatchObject({
      item: null,
      stock: false,
    });
  });

  it("checks every field the server checks, in words", () => {
    const errors = validateOrder(
      form({
        customer: null,
        orderDate: "",
        requestedDate: "tomorrow",
        reference: "r".repeat(128),
        memo: "m".repeat(1025),
        reserveStock: true,
        warehouse: null,
        lines: [],
      }),
    );
    expect(errors).toMatchObject({
      customer: "Choose a customer.",
      orderDate: "Enter a date.",
      requestedDate: "Enter a date, or leave it empty.",
      reference: "Use up to 127 characters.",
      memo: "Use up to 1024 characters.",
      warehouse: "Choose the warehouse the stock is reserved at.",
      noLines: "Add at least one line.",
    });
    expect(hasErrors(errors)).toBe(true);
    expect(hasErrors(validateOrder(form()))).toBe(false);
    // A warehouse is optional until stock is reserved.
    expect(validateOrder(form({ warehouse: null, reserveStock: false })).warehouse).toBeUndefined();
  });

  it("checks a line's quantity, price and discount", () => {
    expect(
      validateLine(sold({ description: " ", quantity: "0", unitPrice: "", discount: "101" })),
    ).toEqual({
      description: "Describe what you are selling.",
      quantity: "Enter a quantity above zero.",
      unitPrice: "Enter a unit price.",
      discount: "Use 100 or less.",
    });
    expect(validateLine(sold({ quantity: "1.123456789" }))?.quantity).toBe(
      "Use at most 8 decimal places.",
    );
    expect(validateLine(sold({ unitPrice: "1.123456789" }))?.unitPrice).toBe(
      "Use at most 8 decimal places.",
    );
    expect(validateLine(sold({ discount: "1.1234567" }))?.discount).toBe(
      "Enter a percentage such as 5 or 2.5.",
    );
    expect(validateLine(sold({ unitPrice: "0" }))).toBeUndefined();
    expect(validateLine(sold({ uom: "u".repeat(33) }))?.uom).toBe("Use up to 32 characters.");
  });

  it("works a line out as the server does: round the extension, then the discount", () => {
    // 3 x 19.99 = 59.9700; 10% of that is 5.997, kept to four places; net 53.9730.
    expect(lineAmount(sold({ quantity: "3", unitPrice: "19.99", discount: "10" }))).toEqual({
      units: 539730n,
      scale: 4,
    });
    // Halves go to the even digit: 0.00005 rounds to 0.0000, 0.00015 to 0.0002.
    expect(lineAmount(sold({ quantity: "1", unitPrice: "0.00005" }))?.units).toBe(0n);
    expect(lineAmount(sold({ quantity: "1", unitPrice: "0.00015" }))?.units).toBe(2n);
    expect(lineAmount(sold({ quantity: "", unitPrice: "1" }))).toBeNull();
    expect(orderTotal([sold({ quantity: "3", unitPrice: "19.99", discount: "10" }), sold()])).toBe(
      "78.9730",
    );
    expect(orderTotal([sold(), sold({ unitPrice: "" })])).toBeNull();
  });

  it("sends the typed text, trimmed, with a zero discount spelled out", () => {
    const input = toOrderInput(
      form({
        reference: " PO-9 ",
        requestedDate: "2026-07-01",
        warehouse: "w-1",
        reserveStock: true,
        memo: " note ",
        lines: [
          sold({ item: catalog(), quantity: " 12.5 ", unitPrice: " 3.20 ", uom: " BOX " }),
          sold({ discount: "2.5", uom: "" }),
        ],
      }),
      "book-1",
    );
    expect(input).toEqual({
      book_id: "book-1",
      party_id: "p-1",
      order_ref: "PO-9",
      order_date: "2026-06-10",
      requested_date: "2026-07-01",
      warehouse_id: "w-1",
      reserve_stock: true,
      memo: "note",
      lines: [
        {
          catalog_item_id: "c-1",
          description: "Widgets",
          uom_code: "BOX",
          ordered_qty: "12.5",
          unit_price: "3.20",
          discount_percent: "0",
          tax_code: null,
        },
        {
          catalog_item_id: null,
          description: "Widgets",
          uom_code: null,
          ordered_qty: "10",
          unit_price: "2.50",
          discount_percent: "2.5",
          tax_code: null,
        },
      ],
    });
  });

  it("puts a draft's line back in the form, with its item named and its stock flag kept", () => {
    const back = lineValuesOf(row({ discount_percent: "7.5", unit_price: "19.99" }), 4);
    expect(back).toMatchObject({
      rowId: 4,
      description: "Widgets",
      quantity: "10",
      unitPrice: "19.99",
      discount: "7.5",
      stock: true,
    });
    expect(back.item).toMatchObject({ id: "c-1", label: "Widget", detail: "WID-1" });
    expect(lineValuesOf(row({ discount_percent: "0", catalog_item_id: null }), 1)).toMatchObject({
      discount: "",
      item: null,
    });
  });

  it("sends a draft line's tax code back unchanged when the draft is edited", () => {
    const back = lineValuesOf(row({ tax_code: "GST18" }), 1);
    expect(back.taxCode).toBe("GST18");
    const input = toOrderInput(form({ lines: [back] }), "book-1");
    expect(input.lines[0]?.tax_code).toBe("GST18");
    expect(
      toOrderInput(form({ lines: [lineValuesOf(row(), 2)] }), "book-1").lines[0]?.tax_code,
    ).toBe(null);
  });

  it("agrees with an independent exact computation for any quantity, price and discount", () => {
    /** A decimal text of `digits` with `places` places, as the form takes it. */
    const text = (digits: number, places: number) => {
      const s = String(digits).padStart(places + 1, "0");
      return places === 0 ? s : `${s.slice(0, -places)}.${s.slice(-places)}`;
    };
    const qty = fc
      .tuple(fc.integer({ min: 1, max: 99999999 }), fc.integer({ min: 0, max: 8 }))
      .map(([n, places]) => text(n, places));
    const price = fc
      .tuple(fc.integer({ min: 0, max: 99999999 }), fc.integer({ min: 0, max: 8 }))
      .map(([n, places]) => text(n, places));
    const discount = fc
      .tuple(fc.integer({ min: 0, max: 100 }), fc.constantFrom(0, 1, 2))
      .map(([n, places]) => (n === 0 ? "" : text(n, places)));
    /** `n / 10^drop`, halves to the even integer. */
    const divide = (n: bigint, drop: number): bigint => {
      const d = 10n ** BigInt(drop);
      const q = n / d;
      const twice = (n % d) * 2n;
      return twice > d || (twice === d && q % 2n === 1n) ? q + 1n : q;
    };
    /** The exact value of a text as an integer and its scale. */
    const units = (t: string): [bigint, number] => {
      const [whole = "0", fraction = ""] = t.split(".");
      return [BigInt(whole + fraction), fraction.length];
    };
    fc.assert(
      fc.property(qty, price, discount, (quantity, unitPrice, percent) => {
        const [q, qs] = units(quantity);
        const [p, ps] = units(unitPrice);
        const scale = qs + ps;
        const extension = scale <= 4 ? q * p * 10n ** BigInt(4 - scale) : divide(q * p, scale - 4);
        const [d, ds] = percent === "" ? [0n, 0] : units(percent);
        // The discount is `extension x percent / 100`, rounded to four places.
        const taken = divide(extension * d, ds + 2);
        const got = lineAmount(sold({ quantity, unitPrice, discount: percent }));
        expect(got).toEqual({ units: extension - taken, scale: 4 });
      }),
      { numRuns: 300 },
    );
  });
});

describe("refusals in words", () => {
  const refusal = (reason: string) => salesRefusal(new Error(reason), "fallback");

  it("words every refusal a sales command can give, never the raw reason", () => {
    for (const [reason, sentence] of [
      [
        "command:party_not_customer",
        "That party is not set up as a customer. Choose another customer.",
      ],
      ["command:warehouse_required_to_reserve", "Choose the warehouse the stock is reserved at."],
      ["command:description_invalid:2", "Line 2 needs a description of 1 to 512 characters."],
      [
        "command:order_currency_not_functional:USD:EUR",
        "Orders are in EUR, the currency the books are kept in. USD is not available.",
      ],
      [
        "command:confirm_requires_draft:CONFIRMED",
        "Only a draft can be confirmed. Reload the page to see where this order stands.",
      ],
      [
        "command:cancel_after_delivery",
        "The customer holds goods from this order, so it cannot be cancelled. Close it short instead.",
      ],
      [
        "command:delivery_exceeds_outstanding:2:1.5:3",
        "Line 2 has only 1.5 left to deliver. Deliver less.",
      ],
      [
        "command:return_exceeds_delivered:1:2.5:3",
        "Line 1 has only 2.5 left to bring back. Return less.",
      ],
      [
        "command:nothing_to_invoice",
        "Everything delivered has been invoiced already. Deliver more, or discard a draft invoice to bill it again.",
      ],
      [
        "command:stock_lines_require_delivery",
        "Enter a quantity for at least one line. An invoice with stock on it is fulfilled by delivering it.",
      ],
      [
        "command:delivery_exceeds_invoiced:1:4:9",
        "Line 1 has only 4 left to deliver. Deliver less.",
      ],
      [
        "command:capability:inventory:issue",
        "You do not have permission to take stock out. Ask someone who can post stock movements.",
      ],
    ] as const) {
      expect(refusal(reason)).toBe(sentence);
    }
    expect(refusal("command:something_new")).toBe("fallback");
    expect(refusal("command:something_new")).not.toMatch(/something_new/);
  });

  it("tells a reused reference from a missing record by the uuid in the reason", () => {
    expect(refusal("command:sales_orders:PO-77")).toBe(
      "An order with this reference already exists for this customer. Choose another reference.",
    );
    expect(refusal("command:sales_orders:11111111-1111-4111-8111-111111111111")).toMatch(
      /could not be found, or it changed/,
    );
    expect(refusal("command:sales_deliveries:d-1")).toBe(
      "A document with this reference already exists. Choose another reference.",
    );
  });

  it("words stock shortages for a delivery and falls back to the stock rules", () => {
    expect(refusal("command:inventory:insufficient_available:a:b:have=2.5:need=4")).toBe(
      "Only 2.5 is available there, because the rest is reserved for other orders. Deliver less, or deliver from another warehouse.",
    );
    expect(refusal("command:inventory:insufficient_physical:a:b:c:have=0:need=4")).toBe(
      "Only 0 is on hand there. Deliver less, or deliver from another warehouse.",
    );
    expect(refusal("command:reservation_overallocate:a:b:available=1:need=5")).toMatch(
      /not enough unreserved stock/,
    );
    expect(refusal("command:period:abc:state=CLOSED")).toBe(
      "That date is not in an open accounting period. Choose a date in an open period.",
    );
  });

  it("recognises a reservation held at another place, and an unknown outcome", () => {
    const mismatch = new Error("command:reservation_location_mismatch:2");
    expect(isReservationMismatch(mismatch)).toBe(true);
    expect(isReservationMismatch(new Error("command:book_mismatch"))).toBe(false);
    expect(refusal("command:reservation_location_mismatch:2")).toBe(
      "The stock for line 2 is reserved at a different place than you are delivering from. Choose what happens to the reservation.",
    );
    expect(salesRefusal(new OutcomeUnknownError(new Error("x")), "fallback")).toMatch(
      /recorded once, not twice/,
    );
  });
});
