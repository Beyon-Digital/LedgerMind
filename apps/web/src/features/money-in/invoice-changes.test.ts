import { describe, expect, it } from "vitest";

import { draftPreview, taxLine } from "../suite/lineTaxFixtures";
import { previewComponentRows } from "./invoice-changes";

describe("tax components in the totals", () => {
  const preview = draftPreview([
    taxLine({ line_key: "supplier" }),
    taxLine({
      line_key: "freight",
      tax_code: "RCM18",
      tax: "0.0000",
      gross: "1000.0000",
      charge_basis: "REVERSE_CHARGE",
      self_assessed: "180.0000",
    }),
  ]);

  it("lists only the supplier's tax under Tax", () => {
    const rows = previewComponentRows(preview);
    expect(rows.length).toBeGreaterThan(0);
    expect(rows.every((row) => row.line_key === "supplier")).toBe(true);
  });

  it("lists reverse-charge tax on its own", () => {
    const rows = previewComponentRows(preview, "REVERSE_CHARGE");
    expect(rows.length).toBeGreaterThan(0);
    expect(rows.every((row) => row.line_key === "freight")).toBe(true);
  });

  it("treats a line from an older server as supplier-charged", () => {
    const older = draftPreview([taxLine({ line_key: "old", charge_basis: undefined })]);
    expect(previewComponentRows(older).length).toBeGreaterThan(0);
    expect(previewComponentRows(older, "REVERSE_CHARGE")).toEqual([]);
  });
});
