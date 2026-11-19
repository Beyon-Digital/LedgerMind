import { describe, expect, it } from "vitest";

import { isStaleCount, refusalSentence } from "./errors";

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

describe("refusals from stock movements", () => {
  const ITEM = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
  const refuse = (reason: string) => refusalSentence(new Error(`command:${reason}`), "fallback");

  it("tells a stale count to be checked and submitted again, and is recognised as one", () => {
    const reason = `stale_count:${ITEM}:${WAREHOUSE}:expected=4:actual=6`;
    const text = refuse(reason);
    expect(text).toMatch(/stock changed after you opened this count/);
    expect(text).toMatch(/submit again/);
    expect(text).not.toMatch(/stale_count|expected=|actual=/);
    expect(isStaleCount(new Error(`command:${reason}`))).toBe(true);
    expect(isStaleCount(new Error("command:warehouse_has_stock"))).toBe(false);
    expect(isStaleCount("stale_count")).toBe(false);
  });

  it("says how much is available when a draw is too large, without trailing zeros", () => {
    const text = refuse(`insufficient_available:${ITEM}:${WAREHOUSE}:have=6.50000000:need=9`);
    expect(text).toMatch(/Only 6\.5 is available/);
    expect(text).toMatch(/release a reservation/);
    expect(text).not.toContain(ITEM);
    expect(refuse(`insufficient_physical:${ITEM}:${WAREHOUSE}:${ITEM}:have=2:need=3`)).toBe(
      "Only 2 is on hand. Lower the quantity.",
    );
  });

  it("says what is still in transit when a receipt is too large", () => {
    expect(refuse(`receive_exceeds_in_transit:${ITEM}:in_transit=1.5:need=2`)).toBe(
      "Only 1.5 is still in transit. Receive that much or less.",
    );
    expect(refuse(`transfer_not_in_transit:${ITEM}:COMPLETED`)).toMatch(/no longer in transit/);
  });

  it("names the date a backdated movement has to follow", () => {
    const text = refuse("backdated_before_issue:2026-06-10:2026-06-15");
    expect(text).toMatch(/Stock already went out on 2026-06-15/);
    expect(text).toMatch(/Use 2026-06-15 or a later date/);
  });

  it("explains a value that would go below zero, a closed period and a missing method", () => {
    expect(
      refuse(`insufficient_value:${ITEM}:${WAREHOUSE}:${ITEM}:have=10.0000:need=20.0000`),
    ).toMatch(/below zero/);
    expect(refuse(`period:${ITEM}:state=CLOSED`)).toMatch(/not in an open accounting period/);
    expect(refuse(`costing_policy_missing:${ITEM}:${WAREHOUSE}`)).toMatch(/how stock is valued/);
    expect(refuse("qty_delta_zero")).toMatch(/nothing to post/);
    expect(refuse("reason_empty")).toMatch(/Say why/);
    expect(refuse(`item_inactive:${ITEM}`)).toMatch(/inactive/);
  });

  it("never lets an id or a raw reason through", () => {
    for (const reason of [
      `insufficient_available:${ITEM}:${WAREHOUSE}:have=1:need=2`,
      `stale_count:${ITEM}:${WAREHOUSE}:expected=1:actual=2`,
      `inv_items:${ITEM}`,
      `inv_transfers:${ITEM}`,
      `location_inactive:${ITEM}`,
    ]) {
      const text = refuse(reason);
      expect(text, reason).not.toContain(ITEM);
      expect(text, reason).not.toMatch(/[a-z]+_[a-z_]+/);
    }
  });
});
