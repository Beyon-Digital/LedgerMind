import { describe, expect, it } from "vitest";

import { NO_TAX, blankLine, entriesOf, lineProblem, linesTotal, toLines } from "./recurringModel";

const line = (over: Partial<ReturnType<typeof blankLine>> = {}) => ({
  ...blankLine(),
  description: "Retainer",
  unit_price: "100",
  ...over,
});

describe("the lines of a recurring invoice", () => {
  it("adds up exactly, rounded to four decimals", () => {
    expect(linesTotal([line({ quantity: "3", unit_price: "0.1" })])).toBe("0.3000");
    expect(linesTotal([line({ quantity: "0.3333", unit_price: "0.0002" })])).toBe("0.0001");
    expect(linesTotal([line({ quantity: "2.5", unit_price: "1,000.40" }), line()])).toBe(
      "2601.0000",
    );
    // What is still being typed counts for nothing.
    expect(linesTotal([line({ unit_price: "" }), line({ unit_price: "ten" })])).toBe("0.0000");
  });

  it("keeps what a stored line holds beyond the boxes", () => {
    const [entry] = entriesOf([
      {
        description: "Retainer",
        quantity: "2.0000",
        unit_price: "1500.5000",
        tax_code: null,
        account_id: "acc-1",
        discount_percent: "5",
      },
    ]);
    expect(entry).toMatchObject({ quantity: "2", unit_price: "1500.5", tax_code: NO_TAX });
    expect(toLines([{ ...entry!, unit_price: "1,600" }])).toEqual([
      {
        description: "Retainer",
        quantity: "2",
        unit_price: "1600",
        tax_code: null,
        account_id: "acc-1",
        discount_percent: "5",
      },
    ]);
  });

  it("says what a line is missing", () => {
    expect(lineProblem(line())).toBeNull();
    expect(lineProblem(line({ description: " " }))).toMatch(/what it is for/);
    expect(lineProblem(line({ quantity: "0.000" }))).toMatch(/quantity/);
    expect(lineProblem(line({ unit_price: "-4" }))).toMatch(/price/);
  });
});
