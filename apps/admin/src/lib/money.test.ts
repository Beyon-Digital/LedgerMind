import { readFileSync, readdirSync, statSync } from "node:fs";
import { join, resolve } from "node:path";

import { describe, expect, it } from "vitest";

import {
  formatDecimal,
  formatMoney,
  validateCurrency,
  validatePlanCode,
  validatePriceAmount,
} from "./money";

describe("formatMoney", () => {
  it("groups digits and trims the 4 dp string to 2 dp when the tail is zero", () => {
    expect(formatMoney("499.0000", "INR")).toBe("INR 499.00");
    expect(formatMoney("1234567.0000", "USD")).toBe("USD 1,234,567.00");
    expect(formatMoney("0.0000", "INR")).toBe("INR 0.00");
  });

  it("keeps significant third and fourth decimals", () => {
    expect(formatDecimal("12.3450")).toBe("12.345");
    expect(formatDecimal("12.3456")).toBe("12.3456");
    expect(formatDecimal("73984.9992")).toBe("73,984.9992");
  });

  it("is exact beyond the float range", () => {
    // 2^53 + 1 and a trailing 0.1234 cannot survive a float round trip.
    expect(formatDecimal("9007199254740993.1234")).toBe("9,007,199,254,740,993.1234");
    expect(String(Number("9007199254740993.1234"))).not.toContain("9007199254740993.1234");
  });

  it("returns unrecognised input untouched rather than guessing", () => {
    expect(formatDecimal("n/a")).toBe("n/a");
  });

  it("never converts money through a float in its source", () => {
    const source = readFileSync(resolve(process.cwd(), "src/lib/money.ts"), "utf8");
    const code = source.replace(/\/\*[\s\S]*?\*\//g, "").replace(/\/\/.*$/gm, "");
    expect(code).not.toMatch(/parseFloat|Number\(|toFixed|Math\.(round|floor|ceil)|\*\s*100\b/);
  });
});

describe("money in the rest of the app", () => {
  function sources(dir: string): string[] {
    return readdirSync(dir).flatMap((name) => {
      const path = join(dir, name);
      if (statSync(path).isDirectory()) return name === "test" ? [] : sources(path);
      return /\.(ts|tsx)$/.test(name) && !/\.test\./.test(name) ? [path] : [];
    });
  }

  it("never parses an amount into a number anywhere in app code", () => {
    const offenders = sources(resolve(process.cwd(), "src")).filter((file) =>
      /(parseFloat|Number|parseInt)\([^)]*amount/i.test(readFileSync(file, "utf8")),
    );
    expect(offenders).toEqual([]);
  });
});

describe("validatePriceAmount", () => {
  it.each(["499", "499.00", "0.0001", "1234.5678", "  12.5  "])("accepts %s", (value) => {
    expect(validatePriceAmount(value).ok).toBe(true);
  });

  it.each([
    ["", "Enter an amount."],
    ["0", "Amount must be greater than zero."],
    ["0.0000", "Amount must be greater than zero."],
    ["1.23456", "Use at most 4 decimal places."],
    ["-5", "Use digits and an optional decimal point, for example 499.00."],
    ["1,000", "Use digits and an optional decimal point, for example 499.00."],
    ["1e3", "Use digits and an optional decimal point, for example 499.00."],
    [".5", "Use digits and an optional decimal point, for example 499.00."],
    ["12.", "Use digits and an optional decimal point, for example 499.00."],
    ["1".repeat(25), "Amount is too large."],
  ])("rejects %j", (value, message) => {
    const result = validatePriceAmount(value);
    expect(result.ok).toBe(false);
    expect(result.message).toBe(message);
  });
});

describe("other validators", () => {
  it("checks currency codes and plan codes against the contract patterns", () => {
    expect(validateCurrency("INR").ok).toBe(true);
    expect(validateCurrency("inr").ok).toBe(false);
    expect(validateCurrency("INRX").ok).toBe(false);
    expect(validatePlanCode("growth-2").ok).toBe(true);
    expect(validatePlanCode("Growth").ok).toBe(false);
    expect(validatePlanCode("a").ok).toBe(false);
    expect(validatePlanCode("-bad").ok).toBe(false);
  });
});
