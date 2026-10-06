import { describe, expect, it } from "vitest";

import { fmtDate, fmtDateTime, money, pick, shortId, statusTone, titleCase } from "./helpers";

describe("workbench helpers", () => {
  it("fmtDate renders ISO dates and wire timestamps", () => {
    expect(fmtDate("2026-10-05")).toBe("Oct 5, 2026");
    expect(fmtDate("2026-10-05T14:32:11+00:00")).toContain("2026");
    expect(fmtDate(null)).toBe("—");
    expect(fmtDate("not-a-date")).toBe("not-a-date");
  });

  it("fmtDateTime renders a compact timestamp", () => {
    expect(fmtDateTime("2026-10-05T14:32:11+00:00")).toMatch(/Oct 5 · \d{2}:\d{2}/);
    expect(fmtDateTime(undefined)).toBe("—");
  });

  it("shortId truncates long identifiers", () => {
    expect(shortId("4f9c2a1b-0000-4000-8000-000000000000")).toBe("4f9c2a1b");
    expect(shortId("short")).toBe("short");
    expect(shortId(null)).toBe("—");
  });

  it("titleCase normalises enum vocabulary", () => {
    expect(titleCase("AWAITING_APPROVAL")).toBe("Awaiting Approval");
    expect(titleCase("draft")).toBe("Draft");
    expect(titleCase(null)).toBe("—");
  });

  it("statusTone maps terminal states only", () => {
    expect(statusTone("COMMITTED")).toBe("success");
    expect(statusTone("active")).toBe("success");
    expect(statusTone("FAILED")).toBe("danger");
    expect(statusTone("PENDING")).toBe("warning");
    expect(statusTone("whatever")).toBe("neutral");
    expect(statusTone(null)).toBe("neutral");
  });

  it("money passes Monetary_Strings through and rejects others", () => {
    expect(money("1234.5000")).toBe("1234.5000");
    expect(money("-42")).toBe("-42");
    expect(money("USD 1,234.5000")).toBe("—");
    expect(money(42)).toBe("—");
    expect(money(null)).toBe("—");
  });

  it("pick returns the first present field", () => {
    expect(pick(null, undefined, "x", "y")).toBe("x");
    expect(pick(null)).toBe("—");
  });
});
