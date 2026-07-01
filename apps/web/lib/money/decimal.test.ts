import { describe, expect, it } from "vitest";

import {
  addMoney,
  asMonetary,
  compareMoney,
  equalsMoney,
  formatMoney,
  isMonetaryString,
  parseDisplay,
  type MonetaryString,
} from "./decimal";

/**
 * Unit tests for the Decimal_Engine (Requirements 2.1, 2.3, 2.4, 2.5).
 *
 * These cover representative examples and edge cases; the universal
 * property-based coverage lives in the Property 2/3/4 tests (tasks 2.3–2.5).
 */

const m = (s: string): MonetaryString => asMonetary(s);

describe("isMonetaryString", () => {
  it("accepts valid finite decimals (signed, fractional, large)", () => {
    expect(isMonetaryString("0")).toBe(true);
    expect(isMonetaryString("1200.0000")).toBe(true);
    expect(isMonetaryString("-3450.75")).toBe(true);
    expect(isMonetaryString("9999999999999999999999.9999")).toBe(true);
  });

  it("rejects non-decimal, empty, and non-finite input without coercion", () => {
    expect(isMonetaryString("")).toBe(false);
    expect(isMonetaryString("   ")).toBe(false);
    expect(isMonetaryString("abc")).toBe(false);
    expect(isMonetaryString("1.2.3")).toBe(false);
    expect(isMonetaryString("$1,200")).toBe(false);
    expect(isMonetaryString("NaN")).toBe(false);
    expect(isMonetaryString("Infinity")).toBe(false);
  });
});

describe("asMonetary", () => {
  it("brands a valid decimal string", () => {
    expect(asMonetary("1200.0000")).toBe("1200.0000");
  });

  it("throws on invalid input rather than approximating", () => {
    expect(() => asMonetary("not-money")).toThrow();
  });
});

describe("addMoney", () => {
  it("sums exactly with no float drift", () => {
    // 0.1 + 0.2 is the canonical IEEE-754 trap; exact decimal must equal 0.3.
    expect(equalsMoney(addMoney([m("0.1"), m("0.2")]), m("0.3"))).toBe(true);
  });

  it("returns 0 for the empty sum", () => {
    expect(equalsMoney(addMoney([]), m("0"))).toBe(true);
  });

  it("sums across the large NUMERIC(28,4) domain exactly", () => {
    const sum = addMoney([
      m("9999999999999999999999.9999"),
      m("0.0001"),
    ]);
    expect(equalsMoney(sum, m("10000000000000000000000.0000"))).toBe(true);
  });
});

describe("compareMoney / equalsMoney", () => {
  it("orders values regardless of formatting", () => {
    expect(compareMoney(m("1.50"), m("1.5000"))).toBe(0);
    expect(compareMoney(m("1.0"), m("2.0"))).toBe(-1);
    expect(compareMoney(m("2.0"), m("1.0"))).toBe(1);
    expect(equalsMoney(m("1.50"), m("1.5000"))).toBe(true);
  });
});

describe("formatMoney", () => {
  it("groups thousands and fixes 4 decimal places", () => {
    expect(formatMoney(m("1200"))).toBe("1,200.0000");
    expect(formatMoney(m("1234567.5"))).toBe("1,234,567.5000");
    expect(formatMoney(m("-3450.75"))).toBe("-3,450.7500");
    expect(formatMoney(m("0"))).toBe("0.0000");
  });
});

describe("parseDisplay round-trip", () => {
  it("is the inverse of formatMoney on the canonical decimal value", () => {
    for (const v of ["0", "1200.0000", "-3450.75", "1234567.8901"]) {
      const value = m(v);
      expect(equalsMoney(parseDisplay(formatMoney(value)), value)).toBe(true);
    }
  });

  it("throws on invalid display text rather than approximating", () => {
    expect(() => parseDisplay("not-a-number")).toThrow();
  });
});
