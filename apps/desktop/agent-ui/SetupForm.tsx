// What a new workspace on this computer starts with. The country fills in the
// rest, from the same list as the web app's own setup.

import { useState, type FormEvent } from "react";
import { Button, Field, Input, Select } from "@finops/ui/primitives";
import { COUNTRIES, CURRENCIES, countryDefaults } from "../../web/src/app/country-defaults";
import type { Setup } from "./shell";

const MONTHS = Array.from({ length: 12 }, (_, month) => ({
  value: String(month + 1),
  label: new Intl.DateTimeFormat("en-GB", { month: "long" }).format(new Date(2026, month, 1)),
}));

export function SetupForm({
  action,
  busy,
  onSubmit,
}: {
  action: string;
  busy: boolean;
  onSubmit: (name: string, setup: Setup) => void;
}): React.JSX.Element {
  const [name, setName] = useState("");
  const [country, setCountry] = useState(COUNTRIES[0]!.code);
  // A choice the person made stays when the country changes.
  const [currency, setCurrency] = useState<string | null>(null);
  const [month, setMonth] = useState<string | null>(null);
  const start = countryDefaults(country);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (!name.trim() || busy) return;
    onSubmit(name.trim(), {
      country,
      currency: currency ?? start.currency,
      year_start_month: Number(month ?? start.yearStartMonth),
    });
  };
  return (
    <form onSubmit={submit} className="flex flex-col gap-4">
      <Field label="Business name">
        {(control) => (
          <Input
            id={control.id}
            autoComplete="organization"
            maxLength={60}
            value={name}
            onChange={(event) => setName(event.target.value)}
          />
        )}
      </Field>
      <Field label="Country">
        {(control) => (
          <Select
            id={control.id}
            value={country}
            options={COUNTRIES.map(({ code, name: label }) => ({ value: code, label }))}
            onValueChange={setCountry}
          />
        )}
      </Field>
      <Field label="Currency">
        {(control) => (
          <Select
            id={control.id}
            value={currency ?? start.currency}
            options={CURRENCIES.map(({ code, name: label }) => ({
              value: code,
              label: `${code} · ${label}`,
            }))}
            onValueChange={setCurrency}
          />
        )}
      </Field>
      <Field label="Financial year starts in">
        {(control) => (
          <Select
            id={control.id}
            value={month ?? String(start.yearStartMonth)}
            options={MONTHS}
            onValueChange={setMonth}
          />
        )}
      </Field>
      <Button type="submit" variant="primary" disabled={busy || !name.trim()}>
        {action}
      </Button>
    </form>
  );
}
