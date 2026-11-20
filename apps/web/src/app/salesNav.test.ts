import { describe, expect, it } from "vitest";

import { TOOL_ENTRIES, activeNavEntry } from "./nav";

describe("the Sales entry", () => {
  it("is in the tools hub, beside Purchases, at its own address", () => {
    const entries = TOOL_ENTRIES.filter((entry) => entry.href === "/app/tools/sales");
    expect(entries.map((entry) => entry.label)).toEqual(["Sales"]);
    const labels = TOOL_ENTRIES.map((entry) => entry.label);
    expect(labels.indexOf("Sales")).toBe(labels.indexOf("Purchases") - 1);
    expect(entries[0]?.group).toBe("records");
  });

  it("highlights Sales on the list and on an order's page", () => {
    expect(activeNavEntry("/app/tools/sales")?.label).toBe("Sales");
    expect(activeNavEntry("/app/tools/sales/some-order")?.label).toBe("Sales");
  });
});
