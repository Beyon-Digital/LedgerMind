import { describe, expect, it } from "vitest";

import { LEGACY_REDIRECTS, placeOf, searchablePages } from "./nav";

describe("the Purchase orders entry", () => {
  it("replaces Procurement in the menu", () => {
    const entries = searchablePages().filter((entry) => entry.href === "/app/tools/purchases");
    expect(entries.map((entry) => entry.label)).toEqual(["Purchase orders"]);
    expect(searchablePages().some((entry) => /procurement/i.test(entry.label))).toBe(false);
  });

  it("sends the old Procurement address to Purchase orders, so old links keep working", () => {
    expect(LEGACY_REDIRECTS["/app/tools/procurement"]).toBe("/app/tools/purchases");
  });

  it("highlights Purchase orders on an order's page", () => {
    for (const path of ["/app/tools/purchases", "/app/tools/purchases/some-order"]) {
      expect(placeOf(path)?.page?.label).toBe("Purchase orders");
      expect(placeOf(path)?.section.label).toBe("Purchases");
    }
  });
});
