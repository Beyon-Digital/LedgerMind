import { describe, expect, it } from "vitest";

import { exportFileName } from "./india-tax";
import { ratePercent } from "./india-tax-words";
import { findTaxRefusal } from "./line-tax";
import { plainDecimal, trimEnd, trimEnds } from "./trim";

describe("trimming", () => {
  it("takes the characters off the ends only", () => {
    expect(trimEnd("a.b).,;", ".,;)")).toBe("a.b");
    expect(trimEnd("...", ".")).toBe("");
    expect(trimEnds("--a--b--", "-")).toBe("a--b");
    expect(trimEnds("---", "-")).toBe("");
    expect(trimEnds("", "-")).toBe("");
  });

  it.each([
    ["9.0000", "9"],
    ["2.5000", "2.5"],
    ["20", "20"],
    ["100", "100"],
    ["0.0000", "0"],
    ["10.", "10"],
    ["1..", "1."],
    ["", ""],
  ])("writes %j as %j", (value, plain) => {
    expect(plainDecimal(value)).toBe(plain);
  });

  it("gives what the patterns it replaces gave", () => {
    const parts = ["0", "00", ".", "1", "-", "a", "/", ")"];
    for (const a of parts)
      for (const b of parts)
        for (const c of parts)
          for (const d of parts) {
            const text = a + b + c + d;
            expect(plainDecimal(text)).toBe(
              text.includes(".")
                ? text.replace(/0+$/, "").replace(/\.$/, "")
                : text,
            );
            expect(trimEnds(text, "-")).toBe(text.replace(/^-+|-+$/g, ""));
            expect(trimEnd(text, ".,;)")).toBe(text.replace(/[.,;)]+$/, ""));
          }
  });

  it("stays quick on long runs that do not end the text", () => {
    const run = (char: string) => char.repeat(200_000);
    const started = performance.now();
    expect(ratePercent(`.${run("0")}1`)).toHaveLength(200_003);
    expect(exportFileName("x", `a${run("-")}b`)).toHaveLength(200_009);
    expect(findTaxRefusal(`tax_code:${run(")")}x`)).toBeNull();
    expect(performance.now() - started).toBeLessThan(2_000);
  });
});
