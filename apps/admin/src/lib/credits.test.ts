import { readFileSync } from "node:fs";
import { resolve } from "node:path";

import { describe, expect, it } from "vitest";

import {
  addCredits,
  adjustmentForRequest,
  creditCost,
  formatCredits,
  fromMicro,
  isUnpriced,
  sumCredits,
  toMicro,
  trimDecimal,
  validateCreditAdjustment,
  validateCreditMultiplier,
  validateCreditRate,
} from "./credits";

describe("toMicro and fromMicro", () => {
  it("scales a decimal string to six places exactly", () => {
    expect(toMicro("12.5")).toBe(12_500_000n);
    expect(toMicro("0.000001")).toBe(1n);
    expect(toMicro("-0.5")).toBe(-500_000n);
    expect(toMicro("+3")).toBe(3_000_000n);
    expect(toMicro("  7  ")).toBe(7_000_000n);
  });

  it("rounds a seventh decimal half away from zero", () => {
    expect(toMicro("1.0000005")).toBe(1_000_001n);
    expect(toMicro("1.0000004")).toBe(1_000_000n);
    expect(toMicro("-1.0000005")).toBe(-1_000_001n);
  });

  it("is exact beyond the float range", () => {
    expect(toMicro("9007199254740993.123456")).toBe(9_007_199_254_740_993_123_456n);
    expect(fromMicro(9_007_199_254_740_993_123_456n)).toBe("9007199254740993.123456");
    expect(String(Number("9007199254740993.123456"))).not.toContain("9007199254740993.123456");
  });

  it.each(["", "abc", "1e3", ".5", "5.", "1,000", "--1", "1 2"])("rejects %j", (value) => {
    expect(toMicro(value)).toBeNull();
  });

  it("renders the six-place wire form, with the sign on negatives only", () => {
    expect(fromMicro(0n)).toBe("0.000000");
    expect(fromMicro(1n)).toBe("0.000001");
    expect(fromMicro(-250_000n)).toBe("-0.250000");
    expect(fromMicro(123_450_000n)).toBe("123.450000");
  });

  it("trims a stored decimal for editing", () => {
    expect(trimDecimal("1.200000")).toBe("1.2");
    expect(trimDecimal("3.000000")).toBe("3");
    expect(trimDecimal("100.000000")).toBe("100");
    expect(trimDecimal("0.000125")).toBe("0.000125");
    expect(trimDecimal("n/a")).toBe("n/a");
  });
});

describe("formatCredits", () => {
  it("groups digits and keeps at least two decimals", () => {
    expect(formatCredits("123.450000")).toBe("123.45");
    expect(formatCredits("1234567")).toBe("1,234,567.00");
    expect(formatCredits("0.000000")).toBe("0.00");
  });

  it("keeps a significant third to sixth decimal", () => {
    expect(formatCredits("0.000125")).toBe("0.000125");
    expect(formatCredits("12.345000")).toBe("12.345");
  });

  it("signs on request and always on a negative", () => {
    expect(formatCredits("50", { signed: true })).toBe("+50.00");
    expect(formatCredits("-1.5", { signed: true })).toBe("-1.50");
    expect(formatCredits("-1.5")).toBe("-1.50");
    expect(formatCredits("0", { signed: true })).toBe("0.00");
    expect(formatCredits("-0.000000", { signed: true })).toBe("0.00");
  });

  it("is exact for digits beyond 2^53 and leaves non-decimals untouched", () => {
    expect(formatCredits("9007199254740993.100000")).toBe("9,007,199,254,740,993.10");
    expect(formatCredits("n/a")).toBe("n/a");
    expect(formatCredits(1_500_000n)).toBe("1.50");
  });
});

describe("addCredits and sumCredits", () => {
  it("adds without float drift", () => {
    expect(addCredits("0.1", "0.2")).toBe("0.300000");
    expect(0.1 + 0.2).not.toBe(0.3);
    expect(addCredits("100.000000", "-100.5")).toBe("-0.500000");
    expect(addCredits("123.45", "50")).toBe("173.450000");
  });

  it("returns null when either side is not a decimal", () => {
    expect(addCredits("x", "1")).toBeNull();
    expect(addCredits("1", "")).toBeNull();
  });

  it("sums decimals exactly and counts non-decimals as zero", () => {
    expect(sumCredits(["0.1", "0.1", "0.1"])).toBe("0.300000");
    expect(sumCredits(["1.000001", null, undefined, "bad", "2"])).toBe("3.000001");
    expect(sumCredits([])).toBe("0.000000");
  });
});

describe("creditCost", () => {
  const rates = { input: "1.2", output: "3.6", multiplier: "2" };

  it("is (prompt/1000 x input + completion/1000 x output) x multiplier", () => {
    expect(creditCost({ prompt: 1000, completion: 1000 }, rates)).toBe(9_600_000n);
    expect(creditCost({ prompt: 500, completion: 0 }, rates)).toBe(1_200_000n);
    expect(creditCost({ prompt: 0, completion: 0 }, rates)).toBe(0n);
  });

  it("treats a missing rate as free and an unpriced model as zero", () => {
    expect(creditCost({ prompt: 1000, completion: 1000 }, { ...rates, output: null })).toBe(
      2_400_000n,
    );
    expect(
      creditCost({ prompt: 1000, completion: 1000 }, { input: "", output: null, multiplier: "5" }),
    ).toBe(0n);
    expect(isUnpriced({ input: "", output: null })).toBe(true);
    expect(isUnpriced({ input: "0", output: null })).toBe(false);
  });

  it("rounds half up at the sixth decimal", () => {
    const tiny = { input: "0.000001", output: null, multiplier: "1" };
    expect(creditCost({ prompt: 500, completion: 0 }, tiny)).toBe(1n);
    expect(creditCost({ prompt: 499, completion: 0 }, tiny)).toBe(0n);
  });

  it("stays exact at the largest inputs", () => {
    const cost = creditCost(
      { prompt: 1_000_000_000, completion: 0 },
      { input: "999999999999.999999", output: null, multiplier: "1000" },
    );
    expect(cost).toBe(999_999_999_999_999_999n * 1_000_000_000n);
  });

  it.each([
    [{ prompt: -1, completion: 0 }, rates],
    [{ prompt: 1.5, completion: 0 }, rates],
    [{ prompt: Number.NaN, completion: 0 }, rates],
    [
      { prompt: 1, completion: 1 },
      { ...rates, multiplier: "0" },
    ],
    [
      { prompt: 1, completion: 1 },
      { ...rates, multiplier: "abc" },
    ],
    [
      { prompt: 1, completion: 1 },
      { ...rates, input: "abc" },
    ],
    [
      { prompt: 1, completion: 1 },
      { ...rates, input: "-1" },
    ],
  ])("returns null for invalid figures %#", (tokens, pricing) => {
    expect(creditCost(tokens, pricing)).toBeNull();
  });
});

describe("validators", () => {
  it.each(["", "  ", "0", "1.25", "0.000001", "999999999999"])("accepts the rate %j", (value) => {
    expect(validateCreditRate(value).ok).toBe(true);
  });

  it.each([
    ["-1", "Use digits and an optional decimal point, for example 1.25."],
    ["1,5", "Use digits and an optional decimal point, for example 1.25."],
    ["1e3", "Use digits and an optional decimal point, for example 1.25."],
    [".5", "Use digits and an optional decimal point, for example 1.25."],
    ["1.1234567", "Use at most 6 decimal places."],
    ["1".repeat(13), "Rate is too large."],
  ])("rejects the rate %j", (value, message) => {
    expect(validateCreditRate(value)).toEqual({ ok: false, message });
  });

  it.each(["1", "0.5", "2.000000", "1000", "1000.000000", "0.000001"])(
    "accepts the multiplier %s",
    (value) => {
      expect(validateCreditMultiplier(value).ok).toBe(true);
    },
  );

  it.each([
    ["", "Enter a multiplier."],
    ["0", "Multiplier must be greater than zero."],
    ["0.000000", "Multiplier must be greater than zero."],
    ["1000.000001", "Multiplier cannot be more than 1000."],
    ["1001", "Multiplier cannot be more than 1000."],
    ["1.0000001", "Use at most 6 decimal places."],
    ["-2", "Use digits and an optional decimal point, for example 1.5."],
    ["x2", "Use digits and an optional decimal point, for example 1.5."],
  ])("rejects the multiplier %j", (value, message) => {
    expect(validateCreditMultiplier(value)).toEqual({ ok: false, message });
  });

  it.each(["50", "-12.5", "+3", "0.000001", "-0.000001", " 7 "])(
    "accepts the adjustment %j",
    (value) => {
      expect(validateCreditAdjustment(value).ok).toBe(true);
    },
  );

  it.each([
    ["", "Enter an amount."],
    ["0", "Amount cannot be zero."],
    ["-0.000000", "Amount cannot be zero."],
    ["1.1234567", "Use at most 6 decimal places."],
    ["abc", "Use digits with an optional sign and decimal point, for example 50 or -12.5."],
    ["1,000", "Use digits with an optional sign and decimal point, for example 50 or -12.5."],
    ["1e3", "Use digits with an optional sign and decimal point, for example 50 or -12.5."],
    ["--5", "Use digits with an optional sign and decimal point, for example 50 or -12.5."],
    ["1".repeat(13), "Amount is too large."],
  ])("rejects the adjustment %j", (value, message) => {
    expect(validateCreditAdjustment(value)).toEqual({ ok: false, message });
  });

  it("sends an adjustment as typed, without a leading plus", () => {
    expect(adjustmentForRequest(" +50.0 ")).toBe("50.0");
    expect(adjustmentForRequest("-12.50")).toBe("-12.50");
  });
});

describe("credits source", () => {
  it("never converts a credit value through a float", () => {
    const source = readFileSync(resolve(process.cwd(), "src/lib/credits.ts"), "utf8");
    const code = source.replace(/\/\*[\s\S]*?\*\//g, "").replace(/\/\/.*$/gm, "");
    expect(code).not.toMatch(/parseFloat|parseInt|Number\(|toFixed|Math\.(round|floor|ceil|trunc)/);
  });
});
