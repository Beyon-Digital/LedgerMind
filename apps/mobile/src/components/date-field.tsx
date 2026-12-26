import React from "react";
import { DatePicker } from "@finops/ui-native";

/** The kit's `DatePicker` for forms that keep a date as text: `YYYY-MM-DD`, or
 * "" for none. `required={false}` offers Clear. */
export function DateField({
  value,
  onChange,
  ...props
}: {
  value: string;
  onChange: (iso: string) => void;
  label?: string;
  placeholder?: string;
  /** First and last day that may be chosen. */
  min?: string;
  max?: string;
  disabled?: boolean;
  required?: boolean;
}): React.JSX.Element {
  return (
    <DatePicker
      {...props}
      value={value || null}
      onValueChange={(next) => onChange(next ?? "")}
    />
  );
}
