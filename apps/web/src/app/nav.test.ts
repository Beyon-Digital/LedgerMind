import { describe, expect, it } from "vitest";

import { activeDestination, activeNavEntry, TOOL_ENTRIES } from "./nav";

describe("the AI activity entry", () => {
  it("is a Control tool at /app/ask/activity, searchable by name", () => {
    const entry = TOOL_ENTRIES.find((tool) => tool.id === "ai-activity");
    expect(entry).toMatchObject({
      label: "AI activity",
      href: "/app/ask/activity",
      group: "control",
    });
  });

  it("titles the page and keeps Copilot as the active destination", () => {
    expect(activeNavEntry("/app/ask/activity")?.label).toBe("AI activity");
    expect(activeDestination("/app/ask/activity")).toBe("ask");
    expect(activeDestination("/app/ask/settings")).toBe("ask");
  });
});
