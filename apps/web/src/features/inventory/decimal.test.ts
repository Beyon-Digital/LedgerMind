import fc from "fast-check";
import { describe, expect, it } from "vitest";

import {
  add,
  compare,
  formatMoney,
  formatQty,
  inboundValue,
  mul,
  outboundValue,
  parseDec,
  ratio,
  roundTo,
  sign,
  sub,
  type Dec,
} from "./decimal";

const dec = (text: string, scale = 12, signed = true): Dec => {
  const parsed = parseDec(text, scale, signed);
  if (!parsed) throw new Error(`not a decimal: ${text}`);
  return parsed;
};

describe("parseDec", () => {
  it("reads plain decimal text and nothing else", () => {
    expect(parseDec("10", 8)).toEqual({ units: 10n, scale: 0 });
    expect(parseDec("0.50", 8)).toEqual({ units: 5n, scale: 1 });
    expect(parseDec("007.5", 8)).toEqual({ units: 75n, scale: 1 });
    for (const bad of ["", " ", "1e3", "1,000", "1.", ".5", "--1", "1 0", "abc", "0x10"]) {
      expect(parseDec(bad, 8, true), bad).toBeNull();
    }
  });

  it("refuses a sign unless one is allowed, and more places than the scale", () => {
    expect(parseDec("-1", 8)).toBeNull();
    expect(parseDec("-1", 8, true)).toEqual({ units: -1n, scale: 0 });
    expect(parseDec("1.123456789", 8)).toBeNull();
    expect(parseDec("1.12345678", 8)).not.toBeNull();
    // Trailing zeros do not count as places.
    expect(parseDec("1.1000000000", 8)).toEqual({ units: 11n, scale: 1 });
  });

  it("refuses a number too large for the columns", () => {
    expect(parseDec("1".repeat(21), 8)).toBeNull();
    expect(parseDec("1".repeat(20), 8)).not.toBeNull();
  });
});

describe("formatting", () => {
  it("renders money with exactly four places and quantities without trailing zeros", () => {
    expect(formatMoney(dec("5"))).toBe("5.0000");
    expect(formatMoney(dec("-1250.5"))).toBe("-1250.5000");
    expect(formatMoney(dec("0"))).toBe("0.0000");
    expect(formatQty(dec("10.00000000"))).toBe("10");
    expect(formatQty(dec("0.5"))).toBe("0.5");
    expect(formatQty(dec("-2.250"))).toBe("-2.25");
  });

  it("drops the zeros a calculation leaves, without reading them as part of the number", () => {
    // 1.5 + 1.5 is held as 30 tenths; it reads 3, not 30.
    expect(formatQty(add(dec("1.5"), dec("1.5")))).toBe("3");
    expect(formatQty(mul(dec("2.5"), dec("4")))).toBe("10");
    expect(formatQty(mul(dec("0.25"), dec("400")))).toBe("100");
    expect(formatQty(sub(dec("1.50"), dec("0.5")))).toBe("1");
  });

  it("rounds money to four places, halves to the even digit, as the server does", () => {
    expect(formatMoney(dec("0.00005"))).toBe("0.0000");
    expect(formatMoney(dec("0.00015"))).toBe("0.0002");
    expect(formatMoney(dec("0.00025"))).toBe("0.0002");
    expect(formatMoney(dec("0.00035"))).toBe("0.0004");
    expect(formatMoney(dec("-0.00015"))).toBe("-0.0002");
    expect(formatMoney(dec("0.00016"))).toBe("0.0002");
    expect(formatMoney(dec("0.00014"))).toBe("0.0001");
  });
});

describe("arithmetic", () => {
  it("adds and subtracts across scales exactly", () => {
    expect(formatQty(add(dec("0.1"), dec("0.2")))).toBe("0.3");
    expect(formatQty(sub(dec("1"), dec("0.00000001")))).toBe("0.99999999");
    expect(compare(dec("2.50"), dec("2.5"))).toBe(0);
  });

  it("multiplies without drift", () => {
    expect(formatQty(mul(dec("3"), dec("0.1")))).toBe("0.3");
    expect(formatMoney(inboundValue(dec("10"), dec("2.5")))).toBe("25.0000");
    expect(formatMoney(inboundValue(dec("0.333"), dec("3")))).toBe("0.9990");
  });

  it("divides to a scale, halves to even", () => {
    expect(formatMoney(ratio(dec("1"), dec("3"), 4))).toBe("0.3333");
    expect(formatMoney(ratio(dec("2"), dec("3"), 4))).toBe("0.6667");
    expect(formatMoney(ratio(dec("1"), dec("8"), 2))).toBe("0.1200");
    expect(formatMoney(ratio(dec("3"), dec("8"), 2))).toBe("0.3800");
    expect(roundTo(dec("2.5"), 0)).toEqual({ units: 2n, scale: 0 });
    expect(roundTo(dec("3.5"), 0)).toEqual({ units: 4n, scale: 0 });
  });
});

describe("outbound value", () => {
  it("takes a share of the value, and the whole value when the stock is emptied", () => {
    // 10 on hand worth 100.0000: 3 leave 30.0000, all 10 leave all of it.
    expect(formatMoney(outboundValue(dec("3"), dec("10"), dec("100")))).toBe("30.0000");
    expect(formatMoney(outboundValue(dec("10"), dec("10"), dec("100")))).toBe("100.0000");
    // 3 on hand worth 10.0000: 1 leaves 3.3333 and the last 2 leave 6.6667.
    expect(formatMoney(outboundValue(dec("1"), dec("3"), dec("10")))).toBe("3.3333");
    expect(formatMoney(outboundValue(dec("2"), dec("3"), dec("10")))).toBe("6.6667");
    // Emptying a balance holding rounding dust clears the dust.
    expect(formatMoney(outboundValue(dec("3"), dec("3"), dec("10.0001")))).toBe("10.0001");
  });
});

describe("properties", () => {
  const money = fc.bigInt({ min: 0n, max: 10n ** 14n }).map((units): Dec => ({ units, scale: 4 }));
  const quantity = fc
    .tuple(fc.bigInt({ min: 1n, max: 10n ** 12n }), fc.integer({ min: 0, max: 8 }))
    .map(([units, scale]): Dec => ({ units, scale }));

  it("addition and subtraction are inverses", () => {
    fc.assert(
      fc.property(quantity, quantity, (a, b) => {
        expect(compare(sub(add(a, b), b), a)).toBe(0);
      }),
      { numRuns: 200 },
    );
  });

  it("money text survives a round trip through the parser", () => {
    fc.assert(
      fc.property(money, (value) => {
        const text = formatMoney(value);
        expect(formatMoney(dec(text, 4))).toBe(text);
        expect(text).toMatch(/^\d+\.\d{4}$/);
      }),
      { numRuns: 200 },
    );
  });

  it("an outflow never removes more value than the stock holds, and a full draw removes all of it", () => {
    fc.assert(
      fc.property(quantity, fc.integer({ min: 0, max: 8 }), money, (onHand, eighths, value) => {
        // A quantity no larger than what is on hand, chosen exactly: whole
        // eighths of it.
        const qty: Dec = { units: (onHand.units * BigInt(eighths)) / 8n, scale: onHand.scale };
        fc.pre(sign(qty) > 0);
        const removed = outboundValue(qty, onHand, value);
        expect(sign(removed)).toBeGreaterThanOrEqual(0);
        expect(compare(removed, value)).toBeLessThanOrEqual(0);
        expect(compare(outboundValue(onHand, onHand, value), value)).toBe(0);
      }),
      { numRuns: 300 },
    );
  });
});
