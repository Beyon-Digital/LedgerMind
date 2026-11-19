import { describe, expect, it } from "vitest";

import { refusalSentence } from "./errors";

const WAREHOUSE = "3f2a9c1e-7b64-4d08-9a15-0c2e6f8b1d47";

describe("refusalSentence", () => {
  it("says a warehouse with stock cannot be deactivated, with what to do", () => {
    const text = refusalSentence(new Error("command:warehouse_has_stock"), "fallback");
    expect(text).toMatch(/still holds stock/);
    expect(text).toMatch(/Move it to another warehouse or write it off/);
    expect(text).not.toMatch(/warehouse_has_stock/);
  });

  it("says a warehouse with a transfer in transit cannot be deactivated", () => {
    expect(refusalSentence(new Error("command:warehouse_has_transit"), "fallback")).toMatch(
      /in transit\. Receive it or cancel it first/,
    );
  });

  it("separates a reused warehouse code from a warehouse that cannot be found", () => {
    expect(refusalSentence(new Error("command:inv_warehouses:NORTH"), "fallback")).toMatch(
      /already exists under a different name/,
    );
    expect(refusalSentence(new Error(`command:inv_warehouses:${WAREHOUSE}`), "fallback")).toMatch(
      /could not be found/,
    );
  });

  it("says a deactivated warehouse keeps its code when a create reuses it", () => {
    const text = refusalSentence(new Error("command:warehouse_code_inactive:NORTH"), "fallback");
    expect(text).toMatch(/deactivated/);
    expect(text).toMatch(/Choose another code/);
    expect(text).not.toMatch(/NORTH|warehouse_code_inactive/);
  });

  it("explains an inactive warehouse without its id", () => {
    const text = refusalSentence(new Error(`command:warehouse_inactive:${WAREHOUSE}`), "fallback");
    expect(text).toMatch(/inactive/);
    expect(text).not.toContain(WAREHOUSE);
  });

  it("never shows a raw reason: unknown refusals use the caller's own sentence", () => {
    expect(refusalSentence(new Error("command:something_new"), "Try again.")).toBe("Try again.");
    expect(refusalSentence(undefined, "Try again.")).toBe("Try again.");
  });
});
