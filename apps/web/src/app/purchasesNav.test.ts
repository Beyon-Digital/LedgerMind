import { describe, expect, it } from "vitest";

import { LEGACY_REDIRECTS, TOOL_ENTRIES, activeNavEntry } from "./nav";

describe("the Purchases entry", () => {
  it("replaces Procurement in the tools hub", () => {
    const entries = TOOL_ENTRIES.filter((entry) => entry.href.includes("purchases"));
    expect(entries.map((entry) => entry.label)).toEqual(["Purchases"]);
    expect(TOOL_ENTRIES.some((entry) => /procurement/i.test(entry.label))).toBe(false);
    expect(entries[0]?.href).toBe("/app/tools/purchases");
  });

  it("sends the old Procurement address to Purchases, so old links keep working", () => {
    expect(LEGACY_REDIRECTS["/app/tools/procurement"]).toBe("/app/tools/purchases");
  });

  it("highlights Purchases on an order's page", () => {
    expect(activeNavEntry("/app/tools/purchases/some-order")?.label).toBe("Purchases");
    expect(activeNavEntry("/app/tools/purchases")?.label).toBe("Purchases");
  });
});
