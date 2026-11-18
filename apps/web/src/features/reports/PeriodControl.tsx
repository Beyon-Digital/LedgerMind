//! Period controls shared by the reports: a preset menu with two date inputs
//! for a custom range, or a single "As at" date for point-in-time reports.

import { Field, Input, Select } from "@finops/ui/primitives";

import { PERIOD_PRESET_OPTIONS, rangeProblem, isValidIsoDate, type PeriodPreset } from "./period";

export interface PeriodValue {
  preset: PeriodPreset;
  customStart: string;
  customEnd: string;
}

export function PeriodControl({
  value,
  onChange,
}: {
  value: PeriodValue;
  onChange: (next: PeriodValue) => void;
}): React.JSX.Element {
  const problem =
    value.preset === "custom" ? rangeProblem(value.customStart, value.customEnd) : null;
  return (
    <>
      <Field label="Period" className="w-full sm:w-48">
        {(control) => (
          <Select
            {...control}
            value={value.preset}
            onValueChange={(preset) => onChange({ ...value, preset: preset as PeriodPreset })}
            options={PERIOD_PRESET_OPTIONS}
          />
        )}
      </Field>
      {value.preset === "custom" ? (
        <>
          <Field label="From" className="w-full sm:w-48">
            {(control) => (
              <Input
                {...control}
                type="date"
                value={value.customStart}
                onChange={(e) => onChange({ ...value, customStart: e.target.value })}
              />
            )}
          </Field>
          <Field label="To" error={problem} className="w-full sm:w-48">
            {(control) => (
              <Input
                {...control}
                type="date"
                value={value.customEnd}
                onChange={(e) => onChange({ ...value, customEnd: e.target.value })}
              />
            )}
          </Field>
        </>
      ) : null}
    </>
  );
}

export function AsAtControl({
  value,
  onChange,
}: {
  value: string;
  onChange: (next: string) => void;
}): React.JSX.Element {
  return (
    <Field
      label="As at"
      error={isValidIsoDate(value) ? null : "Enter a date."}
      className="w-full sm:w-48"
    >
      {(control) => (
        <Input {...control} type="date" value={value} onChange={(e) => onChange(e.target.value)} />
      )}
    </Field>
  );
}
