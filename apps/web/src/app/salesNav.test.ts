import { describe, expect, it } from "vitest";

import { placeOf, searchablePages } from "./nav";

describe("the Sales orders entry", () => {
  it("is in the Sales section at its own address", () => {
    const entries = searchablePages().filter((entry) => entry.href === "/app/tools/sales");
    expect(entries.map((entry) => entry.label)).toEqual(["Sales orders"]);
    expect(entries[0]?.keywords).toBe("Sales");
  });

  it("highlights Sales orders on the list and on an order's page", () => {
    for (const path of ["/app/tools/sales", "/app/tools/sales/some-order"]) {
      expect(placeOf(path)?.page?.label).toBe("Sales orders");
      expect(placeOf(path)?.section.label).toBe("Sales");
    }
  });
});
