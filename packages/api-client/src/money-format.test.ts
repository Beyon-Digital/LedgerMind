import { describe, expect, it } from "vitest";

import { formatMoney } from "./money-format";

const NB = " ";

describe("formatMoney", () => {
  it("handles a very long run of zeros at once", () => {
    const zeros = "0".repeat(200_000);
    const started = performance.now();
    expect(formatMoney(`${zeros}7.${zeros}`, "INR")).toBe("₹7.00");
    expect(formatMoney(`${zeros}.${zeros}1`, "INR")).toBe(`₹0.${zeros}1`);
    expect(formatMoney(zeros, "INR")).toBe("₹0.00");
    expect(performance.now() - started).toBeLessThan(500);
  });

  it.each([
    ["226000.0000", "INR", "₹2,26,000.00"],
    ["12345678.9000", "INR", "₹1,23,45,678.90"],
    ["1000.0000", "INR", "₹1,000.00"],
    ["999", "INR", "₹999.00"],
    ["226000.0000", "USD", "$226,000.00"],
    ["12345678.9", "EUR", "€12,345,678.90"],
    ["5", "gbp", "£5.00"],
    ["1500.0000", "JPY", "¥1,500"],
    ["1500.5000", "JPY", "¥1,500.5"],
    ["1.5000", "KWD", `KWD${NB}1.500`],
    ["1.2345", "BHD", `BHD${NB}1.2345`],
    ["1000", "AED", `AED${NB}1,000.00`],
    ["12.3450", "INR", "₹12.345"],
    ["12.3000", "INR", "₹12.30"],
    ["0.0001", "USD", "$0.0001"],
    ["1.00000000001", "USD", "$1.00000000001"],
    ["-24890.5000", "INR", "-₹24,890.50"],
    ["-0.0000", "INR", "₹0.00"],
    ["-0.0001", "INR", "-₹0.0001"],
    ["000120.0000", "USD", "$120.00"],
    [" 7.0000 ", "USD", "$7.00"],
    ["226000.0000", null, "226,000.00"],
    ["226000.0000", "", "226,000.00"],
  ])("writes %s %s as %s", (amount, currency, expected) => {
    expect(formatMoney(amount, currency)).toBe(expected);
  });

  it.each([
    "",
    "—",
    "abc",
    "12,500",
    "1e3",
    "+5",
    ".5",
    "5.",
    "--1",
    "1 000",
    "NaN",
    "₹1.00",
  ])("shows %j as received", (text) => {
    expect(formatMoney(text, "INR")).toBe(text);
  });

  it("keeps the currencies that share a sign apart", () => {
    const codes = [
      "USD",
      "AUD",
      "CAD",
      "NZD",
      "HKD",
      "SGD",
      "MXN",
      "BRL",
      "TWD",
      "JPY",
      "CNY",
      "GBP",
      "EGP",
      "INR",
      "PKR",
      "CHF",
    ];
    const shown = codes.map((code) => formatMoney("1.5", code));
    expect(new Set(shown).size).toBe(codes.length);
  });
});

/** Seeded, so a failure repeats. */
function generator(seed: number): (below: number) => number {
  let state = seed;
  return (below) => {
    state = (state * 48271) % 2147483647;
    return state % below;
  };
}

/** The exact decimal value of a plain decimal string, as one canonical form. */
function canonical(text: string): string {
  const [, minus = "", whole = "", fraction = ""] =
    /^(-?)(\d+)(?:\.(\d+))?$/.exec(text)!;
  const w = whole.replace(/^0+(?=\d)/, "");
  const f = fraction.replace(/0+$/, "");
  const zero = w === "0" && f === "";
  return `${zero ? "" : minus}${w}${f ? `.${f}` : ""}`;
}

describe("formatMoney properties", () => {
  const currencies = [
    ["INR", 2],
    ["USD", 2],
    ["AUD", 2],
    ["JPY", 0],
    ["KWD", 3],
    ["AED", 2],
    [null, 2],
  ] as const;

  it("loses nothing: symbol and commas removed, the value is the same", () => {
    const next = generator(20261208);
    const digits = (n: number) =>
      Array.from({ length: n }, () => String(next(10))).join("");
    for (let i = 0; i < 5000; i += 1) {
      // Whole parts to 40 digits and fractions to 12, with plenty of zeros.
      const whole = next(8) === 0 ? "0" : digits(1 + next(i % 3 ? 12 : 40));
      const places = i % 2 ? 4 : next(13);
      const fraction = places
        ? next(3) === 0
          ? "0".repeat(places)
          : digits(places)
        : "";
      const amount = `${next(2) ? "-" : ""}${whole}${fraction ? `.${fraction}` : ""}`;
      const [code, usual] = currencies[next(currencies.length)]!;

      const shown = formatMoney(amount, code);
      const bare = shown.replace(/[^0-9.-]/g, "");
      expect(canonical(bare), `${amount} ${code} -> ${shown}`).toBe(
        canonical(amount),
      );

      const [integer = "", decimals = ""] = bare.replace("-", "").split(".");
      expect(decimals.length).toBeGreaterThanOrEqual(usual);
      // Anything past the usual places is there only because it is not zero.
      if (decimals.length > usual) expect(decimals.endsWith("0")).toBe(false);

      const grouped = shown.replace(/^[^0-9]*/, "").split(".")[0]!;
      const pattern =
        code === "INR"
          ? /^(\d{1,3}|\d{1,2}(,\d{2})*,\d{3})$/
          : /^\d{1,3}(,\d{3})*$/;
      expect(grouped).toMatch(pattern);
      expect(grouped.replace(/,/g, "")).toBe(integer);
      expect(shown.startsWith("-")).toBe(canonical(amount).startsWith("-"));
    }
  });
});
