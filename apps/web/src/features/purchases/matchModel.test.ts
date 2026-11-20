import fc from "fast-check";
import { describe, expect, it } from "vitest";

import { formatQty } from "../inventory/decimal";
import type { BillLine, FundableReceiptLine } from "./matchApi";
import {
  billableLines,
  billableOrders,
  billableQty,
  grniFullyBooked,
  initialEntries,
  matchChecks,
  matchLineInputs,
  orderBillLines,
  percentText,
  poLineIdOf,
  poLineRef,
  previewLine,
  qty,
  serverPercent,
  type Entries,
} from "./matchModel";
import type { PoLineRow, PurchaseOrderRow } from "./purchasesApi";

const orderLine = (over: Partial<PoLineRow> = {}): PoLineRow => ({
  po_line_id: "l-1",
  seq: 1,
  line_kind: "GOODS",
  description: "Widgets",
  catalog_item_id: "c-1",
  item_sku: "WID",
  item_name: "Widget",
  stock_linked: true,
  stock_item_id: "i-1",
  uom_code: "EA",
  ordered_qty: "10",
  unit_price: "10",
  extended_amount: "100.0000",
  received_qty: "10",
  returned_qty: "0",
  net_received: "10",
  outstanding: "0",
  billed_qty: "0",
  billed_value: "0.0000",
  cancelled_qty: "0",
  over_tolerance_pct: "0",
  grni_qty: "10",
  account_id: null,
  account_number: null,
  account_name: null,
  ...over,
});

const billLine = (over: Partial<BillLine> = {}): BillLine => ({
  line_id: "b-1",
  ordinal: 1,
  description: "Widgets on the invoice",
  quantity: "10.00000000",
  unit_price: "10.0000",
  source_line_ref: null,
  ...over,
});

const policy = (price: string, quantity: string) => ({
  price_tolerance_pct: price,
  qty_tolerance_pct: quantity,
});

const receiptLine = (over: Partial<FundableReceiptLine> = {}): FundableReceiptLine => ({
  receipt_line_id: "rl-1",
  po_line_id: "l-1",
  receipt_id: "r-1",
  receipt_ref: "GRN-1",
  doc_date: "2026-06-15",
  seq: 1,
  kind: "GOODS_RECEIPT",
  quantity: "10",
  consumed: "0",
  free: "10",
  ...over,
});

const preview = (input: {
  bill?: Partial<BillLine>;
  line?: Partial<PoLineRow>;
  mode?: "TWO_WAY" | "THREE_WAY";
  allocations?: Record<string, string>;
  receipts?: FundableReceiptLine[];
  tolerance?: [string, string] | null;
}) =>
  previewLine({
    billLine: billLine(input.bill),
    entry: {
      poLineId: "l-1",
      mode: input.mode ?? "TWO_WAY",
      allocations: input.allocations ?? {},
    },
    orderLine: orderLine(input.line),
    receiptLines: input.receipts ?? [receiptLine()],
    policy: input.tolerance === null ? null : policy(...(input.tolerance ?? ["5", "0"])),
  });

/** Whole units over a scale as plain text: (12345n, 2) is "123.45". */
const text = (units: bigint, scale: number): string => {
  if (scale === 0) return units.toString();
  const digits = units.toString().padStart(scale + 1, "0");
  return `${digits.slice(0, -scale)}.${digits.slice(-scale)}`;
};

describe("order line references", () => {
  it("names the order line a bill line bills and reads it back", () => {
    fc.assert(
      fc.property(fc.uuid(), (id) => {
        expect(poLineIdOf(poLineRef(id))).toBe(id);
      }),
      { numRuns: 100 },
    );
    expect(poLineRef("abc")).toBe("po-line:abc");
  });

  it("reads nothing from other text", () => {
    for (const other of [null, undefined, "", "po-line:", "sales-line:abc", "abc"]) {
      expect(poLineIdOf(other)).toBeNull();
    }
  });
});

describe("what is left to bill on an order line", () => {
  it("is received, net of returns, less what was billed, never below zero", () => {
    fc.assert(
      fc.property(
        fc.bigInt({ min: 0n, max: 10n ** 12n }),
        fc.bigInt({ min: 0n, max: 10n ** 12n }),
        fc.bigInt({ min: 0n, max: 10n ** 12n }),
        (held, returned, billed) => {
          const line = {
            net_received: text(held, 8),
            billed_qty: text(billed, 8),
          };
          const expected = held > billed ? held - billed : 0n;
          void returned;
          const got = billableQty(line);
          // Compare as units over scale 8.
          const scaled = got.units * 10n ** BigInt(8 - got.scale);
          expect(scaled).toBe(expected);
        },
      ),
      { numRuns: 200 },
    );
  });

  it("lists only the lines with something left, in order", () => {
    const lines = [
      orderLine({ po_line_id: "a", net_received: "5", billed_qty: "5" }),
      orderLine({ po_line_id: "b", net_received: "5", billed_qty: "2" }),
      orderLine({ po_line_id: "c", net_received: "0", billed_qty: "0" }),
    ];
    expect(billableLines(lines).map((l) => l.po_line_id)).toEqual(["b"]);
  });

  it("raises one bill line for each, at the order's price and with the order line's reference", () => {
    const lines = orderBillLines([
      orderLine({
        po_line_id: "b",
        description: "Cable",
        net_received: "5.5",
        billed_qty: "2",
        unit_price: "3.25",
        catalog_item_id: "c-9",
        uom_code: "M",
        grni_qty: "5.5",
      }),
    ]);
    expect(lines).toEqual([
      {
        poLineId: "b",
        description: "Cable",
        quantity: "3.5",
        unitPrice: "3.25",
        catalogItemId: "c-9",
        uomCode: "M",
        sourceLineRef: "po-line:b",
        toGrni: true,
      },
    ]);
  });

  it("books to goods received not invoiced only where the whole held quantity went there", () => {
    expect(grniFullyBooked({ net_received: "10", grni_qty: "10" })).toBe(true);
    expect(grniFullyBooked({ net_received: "10", grni_qty: "12" })).toBe(true);
    expect(grniFullyBooked({ net_received: "10", grni_qty: "9.99999999" })).toBe(false);
    expect(grniFullyBooked({ net_received: "10", grni_qty: "0" })).toBe(false);
    expect(grniFullyBooked({ net_received: "0", grni_qty: "0" })).toBe(false);
  });
});

describe("which orders can be billed", () => {
  const order = (lifecycle: PurchaseOrderRow["lifecycle"], currency = "EUR") =>
    ({ po_id: lifecycle, lifecycle, currency }) as PurchaseOrderRow;

  it("takes orders with goods received, and for a match only those in the bill's currency", () => {
    const orders = [
      order("DRAFT"),
      order("APPROVED"),
      order("PARTIALLY_RECEIVED"),
      order("RECEIVED", "USD"),
      order("CLOSED"),
      order("CANCELLED"),
    ];
    expect(billableOrders(orders).map((o) => o.po_id)).toEqual([
      "PARTIALLY_RECEIVED",
      "RECEIVED",
      "CLOSED",
    ]);
    expect(billableOrders(orders, "EUR").map((o) => o.po_id)).toEqual([
      "PARTIALLY_RECEIVED",
      "CLOSED",
    ]);
  });
});

describe("the price check", () => {
  it("is outside the tolerance exactly when the difference is more than that share of the order price", () => {
    fc.assert(
      fc.property(
        fc.integer({ min: 1, max: 100_000 }),
        fc.integer({ min: 0, max: 200_000 }),
        fc.integer({ min: 0, max: 100 }),
        (orderPrice, billPrice, tolerance) => {
          const got = preview({
            bill: { unit_price: text(BigInt(billPrice), 4) },
            line: { unit_price: text(BigInt(orderPrice), 4) },
            tolerance: [String(tolerance), "0"],
          });
          const difference = Math.abs(billPrice - orderPrice);
          expect(got.priceOutside).toBe(100 * difference > tolerance * orderPrice);
          expect(got.priceDifference.units * 10n ** BigInt(4 - got.priceDifference.scale)).toBe(
            BigInt(billPrice - orderPrice),
          );
        },
      ),
      { numRuns: 200 },
    );
  });

  it("treats a price below the order's as a difference too, as the server does", () => {
    expect(preview({ bill: { unit_price: "9.0000" }, tolerance: ["5", "0"] }).priceOutside).toBe(
      true,
    );
    expect(preview({ bill: { unit_price: "9.5000" }, tolerance: ["5", "0"] }).priceOutside).toBe(
      false,
    );
    expect(preview({ bill: { unit_price: "10.5000" }, tolerance: ["5", "0"] }).priceOutside).toBe(
      false,
    );
    expect(preview({ bill: { unit_price: "10.5001" }, tolerance: ["5", "0"] }).priceOutside).toBe(
      true,
    );
  });

  it("gives the difference as a percentage of the order's price to two places", () => {
    const got = preview({ bill: { unit_price: "10.3333" } });
    expect(percentText(got.pricePercent)).toBe("3.33%");
    expect(formatQty(got.priceDifference)).toBe("0.3333");
  });

  it("with no policy set allows no difference at all", () => {
    expect(preview({ tolerance: null }).priceOutside).toBe(false);
    expect(preview({ bill: { unit_price: "10.0001" }, tolerance: null }).priceOutside).toBe(true);
  });
});

describe("the quantity check, two-way", () => {
  it("funds the lesser of the bill's quantity and what is received and not billed", () => {
    fc.assert(
      fc.property(
        fc.integer({ min: 1, max: 10_000 }),
        fc.integer({ min: 0, max: 10_000 }),
        fc.integer({ min: 0, max: 100 }),
        (declared, left, tolerance) => {
          const got = preview({
            bill: { quantity: String(declared) },
            line: { net_received: String(left), billed_qty: "0" },
            tolerance: ["100", String(tolerance)],
          });
          const funded = Math.min(declared, left);
          expect(formatQty(got.funded)).toBe(String(funded));
          expect(formatQty(got.shortfall)).toBe(String(declared - funded));
          expect(got.qtyOutside).toBe(100 * (declared - funded) > tolerance * declared);
          expect(got.problem).toBe(
            funded === 0 ? "Nothing received on this order line is left to bill." : null,
          );
        },
      ),
      { numRuns: 200 },
    );
  });

  it("counts what earlier bills took as no longer there to fund", () => {
    const got = preview({ line: { net_received: "10", billed_qty: "7" } });
    expect(formatQty(got.funded)).toBe("3");
    expect(formatQty(got.shortfall)).toBe("7");
    expect(got.qtyOutside).toBe(true);
    expect(percentText(got.qtyPercent)).toBe("70%");
  });
});

describe("the quantity check, three-way", () => {
  const entries = (allocations: Record<string, string>) => ({
    mode: "THREE_WAY" as const,
    allocations,
  });

  it("funds what is taken from the named receipt lines", () => {
    const got = preview({
      ...entries({ "rl-1": "4", "rl-2": "6" }),
      receipts: [receiptLine(), receiptLine({ receipt_line_id: "rl-2", free: "8" })],
    });
    expect(formatQty(got.funded)).toBe("10");
    expect(got.problem).toBeNull();
    expect(got.qtyOutside).toBe(false);
  });

  it("counts funding above the bill's quantity as a variance, the way the server does", () => {
    const receipts = [receiptLine(), receiptLine({ receipt_line_id: "rl-2", free: "8" })];
    const line = { net_received: "12", billed_qty: "0" };
    const got = preview({
      ...entries({ "rl-1": "6", "rl-2": "6" }),
      receipts,
      line,
      tolerance: ["5", "5"],
    });
    expect(formatQty(got.funded)).toBe("12");
    expect(formatQty(got.shortfall)).toBe("0");
    expect(formatQty(got.excess)).toBe("2");
    expect(percentText(got.qtyPercent)).toBe("20%");
    expect(got.problem).toBeNull();
    expect(got.qtyOutside).toBe(true);
    expect(
      preview({
        ...entries({ "rl-1": "6", "rl-2": "6" }),
        receipts,
        line,
        tolerance: ["5", "20"],
      }).qtyOutside,
    ).toBe(false);
  });

  it("measures the gap between the bill's quantity and the funding in either direction", () => {
    fc.assert(
      fc.property(
        fc.integer({ min: 1, max: 1_000 }),
        fc.integer({ min: 1, max: 1_000 }),
        fc.integer({ min: 0, max: 100 }),
        (declared, taken, tolerance) => {
          const got = preview({
            ...entries({ "rl-1": String(taken) }),
            bill: { quantity: String(declared) },
            receipts: [receiptLine({ quantity: "1000", free: "1000" })],
            line: { net_received: "1000", billed_qty: "0" },
            tolerance: ["100", String(tolerance)],
          });
          expect(got.qtyOutside).toBe(100 * Math.abs(declared - taken) > tolerance * declared);
        },
      ),
      { numRuns: 200 },
    );
  });

  it("asks for a quantity before it can be sent", () => {
    expect(preview({ ...entries({}) }).problem).toBe(
      "Choose the quantity to take from at least one receipt line.",
    );
    expect(preview({ ...entries({ "rl-1": "0" }) }).problem).toBe(
      "Enter a quantity above zero for each receipt line you use.",
    );
    expect(preview({ ...entries({ "rl-1": "x" }) }).problem).toBe(
      "Enter a quantity above zero for each receipt line you use.",
    );
  });

  it("refuses more than a receipt line has left and more than is left to bill", () => {
    expect(
      preview({
        ...entries({ "rl-1": "5" }),
        receipts: [receiptLine({ free: "3" })],
      }).problem,
    ).toBe("Receipt GRN-1 has only 3 left to bill.");
    expect(
      preview({
        ...entries({ "rl-1": "10" }),
        line: { net_received: "10", billed_qty: "6" },
      }).problem,
    ).toBe("Only 4 of this order line is received and not yet billed.");
  });

  it("ignores receipt lines of other order lines", () => {
    expect(
      preview({
        ...entries({ "rl-9": "5" }),
        receipts: [receiptLine({ receipt_line_id: "rl-9", po_line_id: "l-2" })],
      }).problem,
    ).toBe("Choose the quantity to take from at least one receipt line.");
  });
});

describe("starting from the order line a bill line names", () => {
  it("matches each bill line to the order line its reference names, once", () => {
    const lines = [orderLine({ po_line_id: "l-1" }), orderLine({ po_line_id: "l-2" })];
    const out = initialEntries(
      [
        billLine({ line_id: "b-1", source_line_ref: "po-line:l-2" }),
        billLine({ line_id: "b-2", source_line_ref: "po-line:l-2" }),
        billLine({ line_id: "b-3", source_line_ref: "po-line:elsewhere" }),
        billLine({ line_id: "b-4" }),
      ],
      lines,
    );
    expect(Object.fromEntries(Object.entries(out).map(([id, e]) => [id, e.poLineId]))).toEqual({
      "b-1": "l-2",
      "b-2": null,
      "b-3": null,
      "b-4": null,
    });
    expect(Object.values(out).every((e) => e.mode === "TWO_WAY")).toBe(true);
  });
});

describe("checking a whole match", () => {
  const lines = [
    orderLine({ po_line_id: "l-1", description: "Widgets" }),
    orderLine({ po_line_id: "l-2", description: "Gadgets" }),
  ];
  const bill = [billLine({ line_id: "b-1" }), billLine({ line_id: "b-2", description: "Gadgets" })];
  const run = (entries: Entries, tolerance: [string, string] | null = ["5", "0"]) =>
    matchChecks({
      billLines: bill,
      entries,
      orderLines: lines,
      receiptLines: [receiptLine()],
      policy: tolerance ? policy(...tolerance) : null,
    });
  const two = (poLineId: string | null) => ({
    poLineId,
    mode: "TWO_WAY" as const,
    allocations: {},
  });

  it("needs at least one line matched", () => {
    expect(run({ "b-1": two(null), "b-2": two(null) })).toEqual({
      matched: 0,
      problems: ["Choose an order line for at least one line of the bill."],
      willWait: false,
    });
  });

  it("refuses one order line matched to two bill lines", () => {
    const got = run({ "b-1": two("l-1"), "b-2": two("l-1") });
    expect(got.problems).toEqual(['"Widgets" is matched to more than one bill line.']);
  });

  it("is clear to send when every matched line can be funded, and says whether it will wait", () => {
    expect(run({ "b-1": two("l-1"), "b-2": two(null) })).toEqual({
      matched: 1,
      problems: [],
      willWait: false,
    });
    const over = matchChecks({
      billLines: [billLine({ unit_price: "12.0000" })],
      entries: { "b-1": two("l-1") },
      orderLines: lines,
      receiptLines: [],
      policy: policy("5", "0"),
    });
    expect(over.willWait).toBe(true);
    expect(over.problems).toEqual([]);
  });

  it("names the bill line whose match cannot be sent", () => {
    const got = matchChecks({
      billLines: bill,
      entries: { "b-1": two("l-1"), "b-2": two(null) },
      orderLines: [orderLine({ net_received: "10", billed_qty: "10" })],
      receiptLines: [],
      policy: null,
    });
    expect(got.problems).toEqual([
      "Widgets on the invoice: Nothing received on this order line is left to bill.",
    ]);
  });
});

describe("what is sent", () => {
  it("sends the matched lines only, with receipt quantities only for a three-way line", () => {
    const entries: Entries = {
      "b-1": { poLineId: "l-1", mode: "TWO_WAY", allocations: { "rl-1": "5" } },
      "b-2": { poLineId: "l-2", mode: "THREE_WAY", allocations: { "rl-2": " 3.5 ", "rl-3": "" } },
      "b-3": { poLineId: null, mode: "TWO_WAY", allocations: {} },
    };
    expect(
      matchLineInputs(
        [billLine({ line_id: "b-1" }), billLine({ line_id: "b-2" }), billLine({ line_id: "b-3" })],
        entries,
      ),
    ).toEqual([
      { bill_line_id: "b-1", po_line_id: "l-1", mode: "TWO_WAY", allocations: [] },
      {
        bill_line_id: "b-2",
        po_line_id: "l-2",
        mode: "THREE_WAY",
        allocations: [{ receipt_line_id: "rl-2", qty: "3.5" }],
      },
    ]);
  });
});

describe("reading numbers", () => {
  it("reads decimal text exactly and anything else as zero", () => {
    expect(formatQty(qty("12.50000000"))).toBe("12.5");
    expect(formatQty(qty("1e3"))).toBe("0");
    expect(formatQty(qty(null))).toBe("0");
    expect(formatQty(qty("0.123456789"))).toBe("0");
  });

  it("shows the server's percentages without trailing zeros", () => {
    expect(serverPercent("4.500000")).toBe("4.5%");
    expect(serverPercent("0")).toBe("0%");
    expect(serverPercent("x")).toBe("x");
    expect(percentText(null)).toBe("not available");
  });
});
