import { describe, expect, it } from "vitest";

import { COUNTRIES, CURRENCIES, countryDefaults } from "./country-defaults";

describe("countryDefaults", () => {
  it.each([
    ["IN", "INR", 4],
    ["US", "USD", 1],
    ["GB", "GBP", 4],
    ["AU", "AUD", 7],
    ["AE", "AED", 1],
    ["SG", "SGD", 1],
  ])(
    "starts %s in %s with the year from month %i",
    (code, currency, yearStartMonth) => {
      expect(countryDefaults(code)).toMatchObject({ currency, yearStartMonth });
    },
  );

  it("falls back to US dollars and January for a country it does not list", () => {
    expect(countryDefaults("ZZ")).toEqual({
      currency: "USD",
      yearStartMonth: 1,
    });
  });

  it("only defaults to a currency the form can show", () => {
    const offered = CURRENCIES.map((currency) => currency.code);
    for (const country of COUNTRIES)
      expect(offered).toContain(country.currency);
  });
});
