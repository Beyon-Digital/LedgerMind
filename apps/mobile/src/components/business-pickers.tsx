//! What a business is set up with: its country, the currency of its books and
//! the month its financial year starts. Each is a field that opens a searchable
//! list, the same when a workspace is made and in its settings.

import React from "react";
import { Combobox, FormField, type ComboboxOption } from "@finops/ui-native";
import { COUNTRIES, CURRENCIES } from "@finops/api-client";

import { SearchPicker } from "./search-picker";

const MONTHS = [
  "January",
  "February",
  "March",
  "April",
  "May",
  "June",
  "July",
  "August",
  "September",
  "October",
  "November",
  "December",
] as const;

export const countryName = (code: string): string =>
  COUNTRIES.find((country) => country.code === code)?.name ?? code;

/** The name of a month, 1 to 12. */
export const monthName = (month: number): string =>
  MONTHS[month - 1] ?? String(month);

const countries: ComboboxOption[] = COUNTRIES.map(({ code, name }) => ({
  value: code,
  label: name,
  keywords: [code],
}));

const currencies: ComboboxOption[] = CURRENCIES.map(({ code, name }) => ({
  value: code,
  label: `${code} · ${name}`,
}));

const months: ComboboxOption[] = MONTHS.map((label, index) => ({
  value: String(index + 1),
  label,
}));

function Picker({
  label,
  search,
  options,
  value,
  onChange,
}: {
  label: string;
  search: string;
  options: ComboboxOption[];
  value: string;
  onChange: (value: string) => void;
}): React.JSX.Element {
  // Books can be kept in a value this list does not offer: show it, not "Select".
  const known = options.some((option) => option.value === value);
  return (
    <FormField label={label}>
      <Combobox
        label={label}
        searchPlaceholder={search}
        options={known ? options : [...options, { value, label: value }]}
        value={value}
        onValueChange={(next) => next && onChange(next)}
      />
    </FormField>
  );
}

interface PickerProps<T> {
  value: T;
  onChange: (value: T) => void;
}

export function CountryPicker(props: PickerProps<string>): React.JSX.Element {
  return (
    <Picker
      label="Country"
      search="Search countries"
      options={countries}
      {...props}
    />
  );
}

export function CurrencyPicker(props: PickerProps<string>): React.JSX.Element {
  return (
    <Picker
      label="Base currency"
      search="Search currencies"
      options={currencies}
      {...props}
    />
  );
}

export function YearStartPicker({
  value,
  onChange,
}: PickerProps<number>): React.JSX.Element {
  return (
    <Picker
      label="Financial year starts"
      search="Search months"
      options={months}
      value={String(value)}
      onChange={(next) => onChange(Number(next))}
    />
  );
}

/** Every other currency in use, so a bill in any of them can be entered. */
const OTHER_CODES =
  "AFN ALL AMD ANG AOA ARS AWG AZN BAM BBD BDT BGN BHD BIF BMD BND BOB BRL BSD BTN BWP BYN BZD CAD CDF CHF CLP CNY COP CRC CUP CVE CZK DJF DKK DOP DZD EGP ERN ETB FJD FKP GEL GHS GIP GMD GNF GTQ GYD HKD HNL HTG HUF IDR ILS IQD IRR ISK JMD JOD JPY KES KGS KHR KMF KPW KRW KWD KYD KZT LAK LBP LKR LRD LSL LYD MAD MDL MGA MKD MMK MNT MOP MRU MUR MVR MWK MXN MYR MZN NAD NGN NIO NOK NPR NZD OMR PAB PEN PGK PHP PKR PLN PYG QAR RON RSD RUB RWF SAR SBD SCR SDG SEK SHP SLE SOS SRD SSP STN SVC SYP SZL THB TJS TMT TND TOP TRY TTD TWD TZS UAH UGX UYU UZS VES VND VUV WST XAF XCD XOF XPF YER ZAR ZMW ZWG";
/** The list itself, for a field that also has an answer of its own. */
export const everyCurrency = [
  ...CURRENCIES.map(({ code, name }) => ({
    value: code,
    label: `${code} · ${name}`,
  })),
  ...OTHER_CODES.split(" ").map((code) => ({ value: code, label: code })),
];

/** The currency of one document, which can be any there is. */
export function CurrencyCodePicker({
  value,
  onChange,
}: {
  value: string;
  onChange: (code: string) => void;
}): React.JSX.Element {
  const known =
    !value || everyCurrency.some((option) => option.value === value);
  return (
    <FormField label="Currency">
      <SearchPicker
        label="Currency"
        placeholder="Choose a currency"
        value={value}
        options={
          known ? everyCurrency : [...everyCurrency, { value, label: value }]
        }
        onChange={onChange}
      />
    </FormField>
  );
}
