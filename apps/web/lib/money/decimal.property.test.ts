import fc from "fast-check";
import { describe, expect, it } from "vitest";

import {
  equalsMoney,
  formatMoney,
  isMonetaryString,
  parseDisplay,
  asMonetary,
  type MonetaryString,
} from "./decimal";

/**
 * # Feature: web-application, Property 2: Monetary values are never coerced to
 * a number and round-trip exactly
 *
 * Validates: Requirements 1.6, 2.1, 2.4, 8.4
 *
 * For any valid `Monetary_String` across the `NUMERIC(28,4)` domain (both
 * signs, extreme magnitudes), the value is held as a string (never a JS
 * `number`) and `parseDisplay(formatMoney(v))` denotes the same exact decimal
 * as `v` with no lost fractional digits.
 */

const digit = fc.constantFrom(
  "0",
  "1",
  "2",
  "3",
  "4",
  "5",
  "6",
  "7",
  "8",
  "9",
);

/** A string of `min`..`max` decimal digits. */
const digitRun = (min: number, max: number): fc.Arbitrary<string> =>
  fc.array(digit, { minLength: min, maxLength: max }).map((ds) => ds.join(""));

/**
 * Generates valid `Monetary_String`s spanning the `NUMERIC(28,4)` domain: up
 * to 24 integer digits and up to 4 fractional digits, both signs. Extreme
 * magnitudes (max-width integer parts) and zero-fraction values are included.
 */
const monetaryArb: fc.Arbitrary<MonetaryString> = fc
  .tuple(fc.boolean(), digitRun(1, 24), digitRun(0, 4))
  .map(([negative, intPart, fracPart]) => {
    const body = fracPart.length > 0 ? `${intPart}.${fracPart}` : intPart;
    const signed = negative ? `-${body}` : body;
    return asMonetary(signed);
  });

describe("# Feature: web-application, Property 2: Monetary values are never coerced to a number and round-trip exactly", () => {
  it("holds the value as a string and round-trips it exactly through format/parse", () => {
    fc.assert(
      fc.property(monetaryArb, (v) => {
        // No-number coercion: the value is, and stays, a string.
        expect(typeof v).toBe("string");
        expect(isMonetaryString(v as string)).toBe(true);

        const display = formatMoney(v);
        const recovered = parseDisplay(display);

        // The recovered value is still a string, never a JS number.
        expect(typeof recovered).toBe("string");

        // Round-trip preserves the exact decimal value with no lost
        // fractional digits (decimal equality, independent of canonical form).
        expect(equalsMoney(recovered, v)).toBe(true);
      }),
      { numRuns: 500 },
    );
  });
});
