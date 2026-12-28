//! What a new workspace starts with in each country offered at setup. Every
//! value is a starting point: the person can change it before creating.

export interface CountryDefaults {
  /** ISO 4217 code of the currency the books are kept in. */
  currency: string;
  /** Month the financial year starts, 1 to 12. */
  yearStartMonth: number;
}

export interface Country extends CountryDefaults {
  /** ISO 3166-1 alpha-2 code. */
  code: string;
  name: string;
}

export const COUNTRIES: readonly Country[] = [
  { code: "IN", name: "India", currency: "INR", yearStartMonth: 4 },
  { code: "US", name: "United States", currency: "USD", yearStartMonth: 1 },
  { code: "GB", name: "United Kingdom", currency: "GBP", yearStartMonth: 4 },
  { code: "AU", name: "Australia", currency: "AUD", yearStartMonth: 7 },
  {
    code: "AE",
    name: "United Arab Emirates",
    currency: "AED",
    yearStartMonth: 1,
  },
  { code: "SG", name: "Singapore", currency: "SGD", yearStartMonth: 1 },
];

export const CURRENCIES: readonly { code: string; name: string }[] = [
  { code: "INR", name: "Indian rupee" },
  { code: "USD", name: "US dollar" },
  { code: "EUR", name: "Euro" },
  { code: "GBP", name: "Pound sterling" },
  { code: "AUD", name: "Australian dollar" },
  { code: "AED", name: "UAE dirham" },
  { code: "SGD", name: "Singapore dollar" },
];

const FALLBACK: CountryDefaults = { currency: "USD", yearStartMonth: 1 };

export function countryDefaults(code: string): CountryDefaults {
  return COUNTRIES.find((country) => country.code === code) ?? FALLBACK;
}
