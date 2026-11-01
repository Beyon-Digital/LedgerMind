import { describe, expect, it } from "vitest";
import { glyphFor, iconNames } from "./index";

describe("LedgerMind icon artwork", () => {
  it("provides drawable, consistently sized artwork for every public name", () => {
    for (const name of iconNames) {
      const glyph = glyphFor(name);
      expect(glyph.viewBox, name).toBe("0 0 24 24");
      expect(
        (glyph.stroke?.length ?? 0) + (glyph.fill?.length ?? 0),
        name,
      ).toBeGreaterThan(0);
    }
  });

  it("distinguishes finance destinations that previously shared generic icons", () => {
    for (const [first, second] of [
      ["tax", "documents"],
      ["money-in", "money-out"],
      ["procurement", "inventory"],
      ["customers", "vendors"],
      ["assets", "audit"],
      ["reports", "treasury"],
    ] as const) {
      expect(glyphFor(first)).not.toEqual(glyphFor(second));
    }
  });
});
