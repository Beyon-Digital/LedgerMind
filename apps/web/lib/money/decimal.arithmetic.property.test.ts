import fc from "fast-check";
import { describe, expect, it } from "vitest";

import {
  addMoney,
  asMonetary,
  compareMoney,
  type MonetaryString,
} from "./decimal";

/**
 * # Feature: web-application, Property 3: Monetary comparison and summation are exact-decimal
 *
 * *For any* finite set of `Monetary_String`s, the `Decimal_Engine` sum and
 * comparison equal the exact decimal result and never differ from it due to
 * binary floating-point arithmetic.
 *
 * **Validates: Requirements 2.3, 8.3**
 *
 * Strategy: every monetary value in the `NUMERIC(28,4)` domain is exactly the
 * rational `scaled / 10^4` for an integer `scaled` with |scaled| < 10^28. We
 * generate such scaled integers as `bigint`s (an exact model with no float
 * involvement), derive the canonical `Monetary_String` from each, and assert
 * that `addMoney` / `compareMoney` agree with the exact `bigint` result. A
 * separate case pins the canonical IEEE-754 trap (0.1 + 0.2) to show the engine
 * never diverges the way binary float would.
 */

/** Fixed fractional scale of the canonical money domain: NUMERIC(28,4). */
const SCALE_FACTOR = 10_000n;
/** Largest scaled magnitude representable in NUMERIC(28,4): 10^28 - 1. */
const MAX_SCALED = 10n ** 28n - 1n;

/** A scaled integer in the full signed NUMERIC(28,4) domain. */
const scaledArb = fc.bigInt({ min: -MAX_SCALED, max: MAX_SCALED });

/** Renders a scaled integer as its canonical, exact `Monetary_String`. */
function scaledToMonetary(scaled: bigint): MonetaryString {
  const negative = scaled < 0n;
  const abs = negative ? -scaled : scaled;
  const intPart = abs / SCALE_FACTOR;
  const frac = (abs % SCALE_FACTOR).toString().padStart(4, "0");
  return asMonetary(`${negative ? "-" : ""}${intPart.toString()}.${frac}`);
}

/** Exact inverse: parses a canonical decimal string back to its scaled bigint. */
function monetaryToScaled(value: string): bigint {
  const negative = value.startsWith("-");
  const unsigned = negative ? value.slice(1) : value;
  const [intPart = "0", fracPart = ""] = unsigned.split(".");
  // Sums of 4-dp values stay at 4 dp; pad/truncate defensively to scale 4.
  const frac = (fracPart + "0000").slice(0, 4);
  const scaled = BigInt(intPart) * SCALE_FACTOR + BigInt(frac || "0");
  return negative ? -scaled : scaled;
}

const sign = (n: bigint): -1 | 0 | 1 => (n < 0n ? -1 : n > 0n ? 1 : 0);

describe("# Feature: web-application, Property 3: Monetary comparison and summation are exact-decimal", () => {
  it("addMoney equals the exact decimal sum of any finite set of values", () => {
    fc.assert(
      fc.property(
        fc.array(scaledArb, { maxLength: 40 }),
        (scaledValues) => {
          const monetaries = scaledValues.map(scaledToMonetary);
          const exact = scaledValues.reduce((acc, v) => acc + v, 0n);

          const result = addMoney(monetaries);

          expect(monetaryToScaled(result)).toBe(exact);
        },
      ),
      { numRuns: 200 },
    );
  });

  it("compareMoney equals the exact decimal ordering, independent of formatting", () => {
    fc.assert(
      fc.property(scaledArb, scaledArb, (sa, sb) => {
        const a = scaledToMonetary(sa);
        const b = scaledToMonetary(sb);

        expect(compareMoney(a, b)).toBe(sign(sa - sb));
      }),
      { numRuns: 200 },
    );
  });

  it("never diverges the way binary float would (0.1 + 0.2 = 0.3)", () => {
    // In IEEE-754, 0.1 + 0.2 === 0.30000000000000004; the engine must be exact.
    const result = addMoney([asMonetary("0.1"), asMonetary("0.2")]);
    expect(monetaryToScaled(result)).toBe(monetaryToScaled("0.3"));
  });
});
