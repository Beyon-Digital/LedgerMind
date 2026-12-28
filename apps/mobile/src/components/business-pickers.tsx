//! What a business is set up with: its country, the currency of its books and
//! the month its financial year starts. Each is a field that opens a searchable
//! list, the same when a workspace is made and in its settings.

import React from "react";
import { Combobox, FormField, type ComboboxOption } from "@finops/ui-native";
import { COUNTRIES, CURRENCIES } from "@finops/api-client";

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
