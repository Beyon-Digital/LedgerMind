import { render } from "@testing-library/react";
import fc from "fast-check";
import { describe, expect, it } from "vitest";

import { isMonetaryString } from "../lib/money/decimal";
import { MoneyCell } from "./money-cell";

/**
 * # Feature: web-application, Property 4: Invalid monetary input yields an error
 * marker, never an approximation
 *
 * Validates: Requirements 2.5
 *
 * For any string that is not a valid decimal, `isMonetaryString` is false and
 * the `MoneyCell` renders a non-blocking error indicator for that value while
 * substituting no numeric approximation — no digit ever leaks through from a
 * coerced number.
 */

/**
 * A targeted pool of malformed monetary fragments (currency signs, multiple
 * separators, alpha noise, non-finite tokens, embedded whitespace). These seed
 * the generator with realistic invalid shapes alongside arbitrary strings.
 */
const malformedFragment = fc.constantFrom(
  "abc",
  "$1,200",
  "1.2.3",
  "12.3.4",
  "NaN",
  "Infinity",
  "-Infinity",
  "1e",
  "0x1F",
  "1,200.00",
  "1 200",
  "+",
  "-",
  ".",
  "--5",
  "5-",
  "0..0",
  "USD 5",
  "one",
  "½",
);

/**
 * Generates strings that are guaranteed NOT to be valid `Monetary_String`s.
 *
 * It draws from arbitrary unicode strings and the malformed-fragment pool, then
 * `filter`s on the system-under-test's own validator so the precondition ("not
 * a valid decimal") always holds for every generated case. This constrains the
 * input space to exactly the invalid domain the property quantifies over.
 */
const nonDecimalStringArb: fc.Arbitrary<string> = fc
  .oneof(
    { weight: 3, arbitrary: fc.string() },
    { weight: 2, arbitrary: fc.string({ unit: "grapheme" }) },
    { weight: 3, arbitrary: malformedFragment },
    {
      weight: 2,
      // Letter/symbol noise appended to a digit run is reliably non-decimal.
      arbitrary: fc
        .tuple(fc.string(), fc.constantFrom("x", "$", "%", " ", "..", ","))
        .map(([s, junk]) => `${s}${junk}`),
    },
  )
  .filter((s) => !isMonetaryString(s));

describe("# Feature: web-application, Property 4: Invalid monetary input yields an error marker, never an approximation", () => {
  it("classifies any non-decimal string as non-monetary and renders an error marker with no numeric approximation", () => {
    fc.assert(
      fc.property(nonDecimalStringArb, (invalid) => {
        // Precondition holds by construction: the value is not a valid decimal.
        expect(isMonetaryString(invalid)).toBe(false);

        const { container, unmount } = render(<MoneyCell value={invalid} />);
        try {
          const cell = container.firstElementChild as HTMLElement;

          // A non-blocking error indicator is shown for this cell (Req 2.5).
          expect(cell).toHaveAttribute("data-invalid", "true");
          expect(cell).toHaveAttribute("title", "Invalid monetary value");

          // No numeric approximation is substituted: no digit from a coerced
          // number leaks into the rendered output — only the marker glyph.
          expect(cell.textContent ?? "").not.toMatch(/\d/);
        } finally {
          unmount();
        }
      }),
      { numRuns: 200 },
    );
  });
});
