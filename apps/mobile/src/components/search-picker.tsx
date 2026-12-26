import React from "react";
import { Combobox } from "@finops/ui-native";

export interface SearchOption {
  value: string;
  label: string;
  subtitle?: string;
}

/** The kit's `Combobox` for forms that keep a choice as text, "" for none. */
export function SearchPicker({
  label,
  value,
  placeholder,
  options,
  onChange,
  clearLabel,
  disabled,
}: {
  /** What the field is for; also the sheet's title. */
  label: string;
  value: string;
  placeholder: string;
  options: SearchOption[];
  onChange: (value: string) => void;
  /** For an optional field: the choice that empties it. */
  clearLabel?: string;
  disabled?: boolean;
}): React.JSX.Element {
  return (
    <Combobox
      label={label}
      placeholder={placeholder}
      value={value || null}
      options={options.map((option) => ({
        value: option.value,
        label: option.label,
        detail: option.subtitle,
      }))}
      onValueChange={(next) => onChange(next ?? "")}
      clearable={clearLabel !== undefined}
      clearLabel={clearLabel}
      disabled={disabled}
    />
  );
}
