import fc from "fast-check";
import { describe, expect, it } from "vitest";

import { formatMoney, formatQty, parseDec } from "../inventory/decimal";
import { OutcomeUnknownError } from "../inventory/errors";
import { receiptRefusal } from "./errors";
import type { PoLineRow, ReceiptLineRow } from "./purchasesApi";
import {
  documentPlan,
  entryError,
  entryQuantity,
  isPutIntoStockCandidate,
  isStockLine,
  lineWithoutAccount,
  putPlan,
  receiveChecks,
  receivedSentence,
  returnChecks,
  returnable,
  returnableLines,
  receivableLines,
  returnedSentence,
  taken,
} from "./receiveModel";

const line = (over: Partial<PoLineRow> = {}): PoLineRow => ({
  po_line_id: "l-1",
  seq: 1,
  line_kind: "GOODS",
  description: "Widgets",
  catalog_item_id: null,
  item_sku: null,
  item_name: null,
  stock_linked: false,
  stock_item_id: null,
  uom_code: "EA",
  ordered_qty: "10",
  unit_price: "2.5",
  extended_amount: "25.0000",
  received_qty: "0",
  returned_qty: "0",
  net_received: "0",
  outstanding: "10",
  billed_qty: "0",
  billed_value: "0.0000",
  cancelled_qty: "0",
  over_tolerance_pct: "0",
  grni_qty: "0",
  account_id: "acct",
  account_number: "6100",
  account_name: "Purchases",
  ...over,
});

/** Whole units at four places as text, for example 105000n is "10.5000". */
const fixed4 = (units: bigint): string => {
  const digits = units.toString().padStart(5, "0");
  return `${digits.slice(0, -4)}.${digits.slice(-4)}`;
};

const STOCK = line({ po_line_id: "stock", stock_linked: true, stock_item_id: "item-1" });
const PLAIN = line({ po_line_id: "plain" });
const SERVICE = line({ po_line_id: "service", line_kind: "SERVICE", uom_code: null });

describe("which lines are stock", () => {
  it("is goods that link a stock item; services and other goods are only booked", () => {
    expect(isStockLine(STOCK)).toBe(true);
    expect(isStockLine(PLAIN)).toBe(false);
    expect(isStockLine(SERVICE)).toBe(false);
    // A service never goes into stock, whatever its item says.
    expect(isStockLine({ line_kind: "SERVICE", stock_linked: true })).toBe(false);
  });
});

describe("quantities", () => {
  it("accepts a number above zero with up to eight decimals, and nothing else", () => {
    expect(entryQuantity("4.25")).not.toBeNull();
    expect(entryQuantity("0.00000001")).not.toBeNull();
    for (const bad of ["0", "-1", "1e3", "1,5", "0.000000001", "abc", ""]) {
      expect(entryQuantity(bad)).toBeNull();
    }
  });

  it("treats a blank box as the line left out, and names a bad entry", () => {
    expect(entryError("", null)).toBeNull();
    expect(entryError("   ", null)).toBeNull();
    expect(entryError("x", null)).toMatch(/number above zero/);
    expect(entryError("7", parseDec("6", 8))).toBe("Only 6 can be returned.");
    expect(entryError("6", parseDec("6", 8))).toBeNull();
  });

  it("can return only what is held and not billed, and only for goods", () => {
    const held = line({ net_received: "10", billed_qty: "4" });
    expect(formatQty(returnable(held))).toBe("6");
    expect(formatQty(returnable(line({ net_received: "3", billed_qty: "3" })))).toBe("0");
    expect(formatQty(returnable(line({ line_kind: "SERVICE", net_received: "3" })))).toBe("0");
    expect(
      returnableLines([held, line({ po_line_id: "x", net_received: "3", billed_qty: "3" })]),
    ).toEqual([held]);
  });

  it("can receive only a line with something still on order", () => {
    const done = line({ po_line_id: "done", outstanding: "0" });
    expect(receivableLines([STOCK, done])).toEqual([STOCK]);
  });
});

describe("the document", () => {
  it("splits the value into stock and booked lines, exactly", () => {
    const plan = documentPlan(
      taken([STOCK, PLAIN, SERVICE], { stock: "4", plain: "5.5", service: "1" }),
    );
    expect(plan.stockLines).toBe(1);
    expect(plan.otherLines).toBe(2);
    expect(formatMoney(plan.stockValue)).toBe("10.0000");
    expect(formatMoney(plan.otherValue)).toBe("16.2500");
    expect(plan.lines).toEqual([
      { po_line_id: "stock", quantity: "4" },
      { po_line_id: "plain", quantity: "5.5" },
      { po_line_id: "service", quantity: "1" },
    ]);
  });

  it("matches the server's rounding: a price with eight places rounds half to even at four", () => {
    const priced = line({ po_line_id: "p", unit_price: "0.00005" });
    // 1 x 0.00005 = 0.00005, half way: rounds to the even digit, 0.0000.
    expect(formatMoney(documentPlan(taken([priced], { p: "1" })).otherValue)).toBe("0.0000");
    // 3 x 0.00005 = 0.00015, half way: rounds to 0.0002.
    expect(formatMoney(documentPlan(taken([priced], { p: "3" })).otherValue)).toBe("0.0002");
  });

  it("totals equal the sum of each line's quantity times price rounded to four places, whatever the lines", () => {
    // An independent computation in whole numbers: quantity and price as
    // (digits, places), their product at the sum of the places, rounded half to
    // even at four places.
    const quantity = fc.tuple(fc.integer({ min: 1, max: 99999 }), fc.integer({ min: 0, max: 4 }));
    const price = fc.tuple(fc.integer({ min: 0, max: 99999999 }), fc.integer({ min: 0, max: 8 }));
    const text = ([n, places]: [number, number]) => {
      const digits = String(n).padStart(places + 1, "0");
      return places === 0 ? digits : `${digits.slice(0, -places)}.${digits.slice(-places)}`;
    };
    const roundedAt4 = (units: bigint, places: number): bigint => {
      if (places <= 4) return units * 10n ** BigInt(4 - places);
      const divisor = 10n ** BigInt(places - 4);
      const quotient = units / divisor;
      const twice = (units % divisor) * 2n;
      return twice > divisor || (twice === divisor && quotient % 2n === 1n)
        ? quotient + 1n
        : quotient;
    };
    fc.assert(
      fc.property(
        fc.array(fc.record({ q: quantity, p: price, stock: fc.boolean() }), {
          minLength: 1,
          maxLength: 6,
        }),
        (rows) => {
          const lines = rows.map((r, i) =>
            line({
              po_line_id: `l${i}`,
              unit_price: text(r.p),
              stock_linked: r.stock,
              stock_item_id: r.stock ? "item" : null,
            }),
          );
          const entries = Object.fromEntries(rows.map((r, i) => [`l${i}`, text(r.q)]));
          const plan = documentPlan(taken(lines, entries));
          const sum = (stock: boolean) =>
            rows
              .filter((r) => r.stock === stock)
              .reduce(
                (acc, r) => acc + roundedAt4(BigInt(r.q[0]) * BigInt(r.p[0]), r.q[1] + r.p[1]),
                0n,
              );
          expect(plan.stockLines + plan.otherLines).toBe(rows.length);
          expect(formatMoney(plan.stockValue)).toBe(fixed4(sum(true)));
          expect(formatMoney(plan.otherValue)).toBe(fixed4(sum(false)));
        },
      ),
      { numRuns: 100 },
    );
  });

  it("finds a booked line that has no account", () => {
    const bare = line({ po_line_id: "bare", account_id: null, description: "Cable" });
    expect(lineWithoutAccount(taken([STOCK, bare], { stock: "1", bare: "1" }))).toBe(bare);
    // A stock line needs no account of its own: the item's inventory account is used.
    expect(lineWithoutAccount(taken([{ ...STOCK, account_id: null }], { stock: "1" }))).toBeNull();
  });
});

describe("what a receipt or return needs before it is sent", () => {
  const base = {
    reference: "GRN-1",
    lines: [STOCK, PLAIN],
    entries: { stock: "1" },
    warehouse: "w",
    grniAccount: "2999",
  };

  it("is satisfied by a reference, a quantity, a warehouse for stock and an account", () => {
    const checks = receiveChecks(base);
    expect(Object.values(checks).every((c) => c === null)).toBe(true);
  });

  it("asks for each thing that is missing", () => {
    expect(receiveChecks({ ...base, reference: " " }).reference).toBe(
      "Enter the delivery note reference.",
    );
    expect(receiveChecks({ ...base, entries: {} }).quantities).toBe(
      "Enter a quantity for at least one line.",
    );
    expect(receiveChecks({ ...base, entries: { stock: "x" } }).quantities).toBe(
      "Check the quantities.",
    );
    expect(receiveChecks({ ...base, warehouse: null }).warehouse).toBe("Choose a warehouse.");
    // No warehouse is needed when no stock line is received.
    expect(
      receiveChecks({ ...base, entries: { plain: "1" }, warehouse: null }).warehouse,
    ).toBeNull();
    expect(receiveChecks({ ...base, grniAccount: null }).account).toBe("Choose an account.");
    expect(receiveChecks({ ...base, reference: "x".repeat(128) }).reference).toMatch(/up to 127/);
  });

  it("asks a return for the adjustment account only when stock goes back", () => {
    const held = [
      line({ po_line_id: "stock", stock_linked: true, stock_item_id: "i", net_received: "5" }),
      line({ po_line_id: "plain", net_received: "5" }),
    ];
    const input = {
      reference: "RET-1",
      lines: held,
      entries: { stock: "1" },
      grniAccount: "2999",
      adjustmentAccount: null,
    };
    expect(returnChecks(input).adjustment).toBe("Choose an account.");
    expect(returnChecks({ ...input, entries: { plain: "1" } }).adjustment).toBeNull();
    expect(returnChecks({ ...input, entries: { stock: "6" } }).quantities).toBe(
      "Check the quantities.",
    );
  });
});

describe("sentences", () => {
  it("say what was recorded from what was sent", () => {
    const plan = documentPlan(
      taken([STOCK, PLAIN, SERVICE], { stock: "1", plain: "1", service: "1" }),
    );
    expect(receivedSentence("GRN-1", plan, { lifecycle: "POSTED", deduplicated: false })).toBe(
      "Received GRN-1: 1 line into stock, 2 lines booked.",
    );
    expect(
      receivedSentence("GRN-1", plan, { lifecycle: "PENDING_TOLERANCE", deduplicated: false }),
    ).toMatch(/waiting for approval/);
    expect(receivedSentence("GRN-1", plan, { lifecycle: "POSTED", deduplicated: true })).toMatch(
      /already recorded/,
    );
    expect(returnedSentence("RET-1", plan)).toBe(
      "Returned RET-1: 1 line out of stock, 2 lines unbooked.",
    );
  });
});

describe("putting an approved receipt into stock", () => {
  const receiptLine = (over: Partial<ReceiptLineRow>): ReceiptLineRow => ({
    receipt_line_id: "rl",
    po_line_id: "stock",
    seq: 1,
    kind: "GOODS_RECEIPT",
    quantity: "4",
    unit_price: "2.5",
    value_amount: "10.0000",
    ...over,
  });

  it("is offered for a posted receipt that was not processed", () => {
    const base = { doc_kind: "RECEIPT", lifecycle: "POSTED", stocked: false } as const;
    expect(isPutIntoStockCandidate(base)).toBe(true);
    expect(isPutIntoStockCandidate({ ...base, stocked: true })).toBe(false);
    expect(isPutIntoStockCandidate({ ...base, lifecycle: "PENDING_TOLERANCE" })).toBe(false);
    expect(isPutIntoStockCandidate({ ...base, doc_kind: "RETURN" })).toBe(false);
  });

  it("covers every receipt line exactly once, between stock lines and booked lines", () => {
    const plan = putPlan(
      [
        receiptLine({}),
        receiptLine({ receipt_line_id: "rl-2", po_line_id: "plain", value_amount: "5.0000" }),
        receiptLine({
          receipt_line_id: "rl-3",
          po_line_id: "service",
          kind: "SERVICE_ACCEPTANCE",
          value_amount: "40.0000",
        }),
      ],
      [STOCK, PLAIN, SERVICE],
    );
    expect(plan.lines).toEqual([
      { receipt_line_id: "rl", item_id: "item-1", location_id: null, uom: "EA" },
    ]);
    expect(plan.accrueOnly).toEqual(["rl-2", "rl-3"]);
    expect(formatMoney(plan.stockValue)).toBe("10.0000");
    expect(formatMoney(plan.otherValue)).toBe("45.0000");
    expect(plan.withoutAccount).toBeNull();
    expect(plan.missing).toBe(false);
  });

  it("names a booked line with no account, and a line the page does not know", () => {
    const bare = line({ po_line_id: "plain", account_id: null, description: "Cable" });
    const plan = putPlan(
      [
        receiptLine({ receipt_line_id: "rl-2", po_line_id: "plain" }),
        receiptLine({ receipt_line_id: "rl-9", po_line_id: "gone" }),
      ],
      [bare],
    );
    expect(plan.withoutAccount).toBe(bare);
    expect(plan.missing).toBe(true);
  });
});

describe("refusals in words", () => {
  const sentence = (reason: string) => receiptRefusal(new Error(reason), "fallback");

  it("says each refusal a person can act on, and never the raw reason", () => {
    expect(sentence("command:po_line_account_required:3")).toMatch(/^Line 3 of this document/);
    expect(sentence("command:grni_role_unmapped")).toMatch(/goods received not invoiced account/);
    expect(sentence("command:stock_adjustment_role_unmapped")).toMatch(/stock adjustment account/);
    expect(sentence("command:return_exceeds:2:5")).toMatch(/more than can be returned/);
    expect(sentence("command:service_not_returnable")).toBe("A service cannot be returned.");
    expect(sentence("command:receipt_not_posted:PENDING_TOLERANCE")).toMatch(
      /can no longer be put into stock/,
    );
    expect(sentence("command:inventory:insufficient_available:i:w:have=0.5:need=2")).toMatch(
      /Only 0.5 is in stock/,
    );
  });

  it("falls back to the stock and order sentences, then to the caller's own", () => {
    expect(sentence("command:inventory:warehouse_inactive:w")).toMatch(/inactive/);
    expect(sentence("command:submit_requires_draft:APPROVED")).toMatch(/Only a draft/);
    expect(sentence("command:never_heard_of_it")).toBe("fallback");
  });

  it("does not claim nothing was recorded when the outcome is unknown", () => {
    expect(receiptRefusal(new OutcomeUnknownError(new Error("net")), "fallback")).toMatch(
      /could not confirm whether this was recorded/,
    );
  });
});
