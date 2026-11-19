import fc from "fast-check";
import { describe, expect, it } from "vitest";

import { add, compare, formatMoney, formatQty, parseDec, sign, type Dec } from "./decimal";
import type { BalanceReading } from "./movementData";
import {
  available,
  countOutcome,
  countShortfall,
  countedError,
  outflowOutcome,
  outflowShortfall,
  parseCounted,
  parseQuantity,
  parseUnitCost,
  parseValueChange,
  quantityError,
  reasonError,
  receiptOutcome,
  resultSentence,
  revaluationOutcome,
  signedMoney,
  signedQty,
  unitCostError,
  valueChangeError,
} from "./movementModel";

const dec = (text: string): Dec => {
  const parsed = parseDec(text, 12, true);
  if (!parsed) throw new Error(`not a decimal: ${text}`);
  return parsed;
};

const reading = (
  quantity: string,
  value: string,
  unitCost: string,
  reserved = "0",
): BalanceReading => ({
  quantity: dec(quantity),
  reserved: dec(reserved),
  value: dec(value),
  unitCost: dec(unitCost),
  version: 3,
});

describe("input rules", () => {
  it("accepts a quantity above zero with up to eight decimals", () => {
    expect(parseQuantity("2.5")).not.toBeNull();
    expect(parseQuantity("0")).toBeNull();
    expect(parseQuantity("-1")).toBeNull();
    expect(parseQuantity("0.123456789")).toBeNull();
    expect(quantityError("")).toBe("Enter the quantity.");
    expect(quantityError("x")).toMatch(/above zero/);
    expect(quantityError("3")).toBeNull();
  });

  it("lets a count be zero but never negative", () => {
    expect(parseCounted("0")).not.toBeNull();
    expect(parseCounted("-1")).toBeNull();
    expect(countedError("")).toMatch(/counted/);
    expect(countedError("0")).toBeNull();
  });

  it("holds unit cost to four decimals and a value change to a signed non-zero amount", () => {
    expect(parseUnitCost("2.5")).not.toBeNull();
    expect(parseUnitCost("0")).not.toBeNull();
    expect(parseUnitCost("2.12345")).toBeNull();
    expect(unitCostError("2.12345")).toMatch(/4 decimals/);
    expect(parseValueChange("-5")).not.toBeNull();
    expect(parseValueChange("0")).toBeNull();
    expect(parseValueChange("0.00001")).toBeNull();
    expect(valueChangeError("")).toMatch(/Enter how much/);
    expect(valueChangeError("0")).toMatch(/other than zero/);
    expect(valueChangeError("12.5")).toBeNull();
  });

  it("requires a reason of up to 200 characters", () => {
    expect(reasonError("   ")).toMatch(/Say why/);
    expect(reasonError("x".repeat(201))).toMatch(/200/);
    expect(reasonError("Water damage")).toBeNull();
  });
});

describe("what a movement does to the stock", () => {
  it("a receipt adds quantity and value", () => {
    const out = receiptOutcome(reading("10", "100", "10"), dec("5"), dec("12.5"));
    expect(formatMoney(out.valueChange)).toBe("62.5000");
    expect(formatQty(out.quantityAfter)).toBe("15");
    expect(formatMoney(out.valueAfter)).toBe("162.5000");
  });

  it("a count that finds more adds it at the current unit cost", () => {
    const out = countOutcome(reading("10", "100", "10"), dec("12"));
    expect(formatQty(out.difference)).toBe("2");
    expect(formatMoney(out.valueChange)).toBe("20.0000");
    expect(formatQty(out.quantityAfter)).toBe("12");
    expect(formatMoney(out.valueAfter)).toBe("120.0000");
  });

  it("a count that finds less takes its share of the value, and zero clears it all", () => {
    const some = countOutcome(reading("3", "10", "3.33333333"), dec("2"));
    expect(formatQty(some.difference)).toBe("-1");
    expect(formatMoney(some.valueChange)).toBe("-3.3333");
    expect(formatMoney(some.valueAfter)).toBe("6.6667");
    const none = countOutcome(reading("3", "10.0001", "3.33336667"), dec("0"));
    expect(formatMoney(none.valueAfter)).toBe("0.0000");
  });

  it("a count below the reserved quantity is refused in words, a count at it is not", () => {
    const r = reading("5", "50", "10", "2");
    expect(countShortfall(r, dec("1"), "EA")).toMatch(/2 EA of this stock is reserved/);
    expect(countShortfall(r, dec("2"), "EA")).toBeNull();
    expect(countShortfall(r, dec("7"), "EA")).toBeNull();
    expect(countShortfall(reading("5", "50", "10"), dec("0"), "EA")).toBeNull();
  });

  it("a count that agrees changes nothing", () => {
    const out = countOutcome(reading("4", "8", "2"), dec("4.00"));
    expect(sign(out.difference)).toBe(0);
    expect(formatMoney(out.valueChange)).toBe("0.0000");
  });

  it("an outflow leaves quantity and value behind", () => {
    const out = outflowOutcome(reading("10", "100", "10"), dec("4"));
    expect(formatMoney(out.valueChange)).toBe("-40.0000");
    expect(formatQty(out.quantityAfter)).toBe("6");
    expect(formatMoney(out.valueAfter)).toBe("60.0000");
  });

  it("a revaluation moves value and leaves quantity alone", () => {
    const out = revaluationOutcome(reading("10", "100", "10"), dec("-25"));
    expect(formatQty(out.quantityAfter)).toBe("10");
    expect(formatMoney(out.valueAfter)).toBe("75.0000");
  });

  it("reserved stock cannot leave", () => {
    const r = reading("10", "100", "10", "4");
    expect(formatQty(available(r))).toBe("6");
    expect(outflowShortfall(r, dec("6"), "EA")).toBeNull();
    expect(outflowShortfall(r, dec("7"), "EA")).toBe("Only 6 EA is available. Lower the quantity.");
    expect(outflowShortfall(reading("5", "50", "10", "5"), dec("1"), "EA")).toMatch(
      /None of this stock is available/,
    );
  });

  it("writes signs onto changes", () => {
    expect(signedMoney(dec("20"))).toBe("+20.0000");
    expect(signedMoney(dec("-20"))).toBe("-20.0000");
    expect(signedMoney(dec("0"))).toBe("0.0000");
    expect(signedQty(dec("2"))).toBe("+2");
    expect(signedQty(dec("-2.5"))).toBe("-2.5");
  });

  it("says what the server recorded, from its own result", () => {
    expect(
      resultSentence("Received 5 EA of Widget", "EA", {
        quantity: "15",
        value: "162.5000",
        quantityChange: "5",
        valueChange: "62.5000",
      }),
    ).toBe("Received 5 EA of Widget. On hand is now 15 EA, worth 162.5000.");
    expect(
      resultSentence("Counted Widget", "EA", {
        quantity: "",
        value: "",
        quantityChange: "",
        valueChange: "",
      }),
    ).toBe("Counted Widget.");
  });
});

describe("properties", () => {
  const stock = fc
    .tuple(
      fc.integer({ min: 1, max: 1_000_000 }),
      fc.integer({ min: 0, max: 1_000_000_000 }),
      fc.integer({ min: 0, max: 8 }),
    )
    .map(([units, valueUnits, scale]) => {
      const quantity: Dec = { units: BigInt(units), scale };
      const value: Dec = { units: BigInt(valueUnits), scale: 4 };
      return reading(formatQty(quantity), formatMoney(value), "0");
    });
  const counted = fc
    .integer({ min: 0, max: 1_000_000 })
    .map((n): Dec => ({ units: BigInt(n), scale: 2 }));

  it("a count always lands on the counted quantity and never leaves negative value", () => {
    fc.assert(
      fc.property(stock, counted, (balance, target) => {
        const out = countOutcome(balance, target);
        expect(compare(out.quantityAfter, target)).toBe(0);
        expect(sign(out.valueAfter)).toBeGreaterThanOrEqual(0);
        // Counting the shelf empty clears the value completely.
        if (sign(target) === 0) expect(formatMoney(out.valueAfter)).toBe("0.0000");
        // The value after is the value before plus the change, exactly.
        expect(compare(out.valueAfter, add(balance.value, out.valueChange))).toBe(0);
      }),
      { numRuns: 200 },
    );
  });
});
