import {
  DESTINATIONS,
  SECONDARY_ENTRIES,
  TOOL_ENTRIES,
  activeDestination,
  navLabelFor,
} from "../src/lib/nav";

describe("mobile nav (v2 IA)", () => {
  it("has exactly the four destinations in the bottom tab bar", () => {
    expect(DESTINATIONS.map((d) => d.id)).toEqual([
      "home",
      "tasks",
      "money",
      "ask",
    ]);
    expect(DESTINATIONS.map((d) => d.route)).toEqual([
      "/home",
      "/tasks",
      "/money",
      "/ask",
    ]);
  });

  it("every screen stays reachable through More tools", () => {
    const routes = TOOL_ENTRIES.map((t) => t.route);
    expect(routes).toContain("/banking");
    expect(routes).toContain("/accounting/accounts");
    expect(routes).toContain("/inventory");
    expect(routes).toContain("/reports");
    expect(routes).toContain("/money/evidence");
    expect(routes).toContain("/automations");
    expect(routes).toContain("/money/incoming");
    expect(routes).toContain("/sales/customers");
    expect(routes).toContain("/money/bills");
    expect(routes).toContain("/purchases/vendors");
    expect(routes).toContain("/messages");
    // The AI settings and AI activity screens (requirement 9.5), in Control.
    for (const route of ["/ask/settings", "/ask/activity"]) {
      expect(TOOL_ENTRIES.find((t) => t.route === route)?.group).toBe(
        "control",
      );
    }
    // Secondary navigation
    expect(SECONDARY_ENTRIES.map((i) => i.route)).toEqual([
      "/more",
      "/workspace",
      "/settings",
    ]);
  });

  it("nav ids are unique", () => {
    const ids = [...DESTINATIONS, ...TOOL_ENTRIES, ...SECONDARY_ENTRIES].map(
      (i) => i.id,
    );
    expect(new Set(ids).size).toBe(ids.length);
  });

  it("maps sub-surfaces back to their destination tab", () => {
    expect(activeDestination("/home")).toBe("home");
    expect(activeDestination("/tasks")).toBe("tasks");
    expect(activeDestination("/money")).toBe("money");
    expect(activeDestination("/ask")).toBe("ask");
    expect(activeDestination("/money/incoming")).toBe("money");
    expect(activeDestination("/purchases/bills")).toBe("money");
    expect(activeDestination("/banking")).toBe("money");
    expect(activeDestination("/messages")).toBe("ask");
    expect(activeDestination("/ask/settings")).toBe("ask");
    expect(activeDestination("/ask/activity")).toBe("ask");
    expect(activeDestination("/settings")).toBe("");
  });

  it("resolves labels for the context bar", () => {
    expect(navLabelFor("/home")).toBe("Home");
    expect(navLabelFor("/money/incoming")).toBe("Money coming in");
    expect(navLabelFor("/ask")).toBe("Ask");
    expect(navLabelFor("/ask/settings")).toBe("AI settings");
    expect(navLabelFor("/ask/activity")).toBe("AI activity");
    expect(navLabelFor("/nope")).toBe("LedgerMind");
  });
});
