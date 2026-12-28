import React, { useState } from "react";
import { Keyboard, type StyleProp, type ViewStyle } from "react-native";

import { ChoiceSheet } from "./choice-sheet";
import { PickerField } from "./picker-field";
import { useControllable } from "./use-controllable";

export interface ComboboxOption {
  /** What is stored. Non-empty and unique in the list. Never shown. */
  value: string;
  /** What the user sees and searches. */
  label: string;
  /** A second line (for example a code or a group). Searched too. */
  detail?: string;
  /** Other words that should find this option. Never shown. */
  keywords?: readonly string[];
  disabled?: boolean;
}

export interface ComboboxProps {
  options: readonly ComboboxOption[];
  /** The chosen option's `value`, or `null` for none, when the caller holds it.
   * Leave it out and the combobox holds its own, from `defaultValue`. */
  value?: string | null;
  defaultValue?: string | null;
  onValueChange?: (value: string | null) => void;
  /** What the field is for: it names the field and titles the list. */
  label: string;
  placeholder?: string;
  searchPlaceholder?: string;
  emptyText?: string;
  disabled?: boolean;
  invalid?: boolean;
  /** Allow clearing back to nothing. */
  clearable?: boolean;
  clearLabel?: string;
  style?: StyleProp<ViewStyle>;
}

/** Rows drawn at once: a longer list is reached by searching. */
const SHOWN = 60;

function fold(text: string): string {
  return text.normalize("NFKD").toLowerCase();
}

/** Every word typed must appear somewhere in the label, detail or keywords. */
function matches(option: ComboboxOption, words: readonly string[]): boolean {
  if (words.length === 0) return true;
  const haystack = fold(
    [option.label, option.detail ?? "", ...(option.keywords ?? [])].join(" "),
  );
  return words.every((word) => haystack.includes(word));
}

/** The web `Combobox` on native: one choice from a list too long to scan. The
 * list opens in the platform's sheet with its search field. */
export function Combobox({
  options,
  value: valueProp,
  defaultValue = null,
  onValueChange,
  label,
  placeholder = "Select",
  searchPlaceholder = "Search",
  emptyText = "No matches",
  disabled,
  invalid,
  clearable,
  clearLabel = "Clear",
  style,
}: ComboboxProps): React.JSX.Element {
  const [value, setValue] = useControllable<string | null>(
    valueProp,
    defaultValue,
    onValueChange,
  );
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const chosen = options.find((option) => option.value === value) ?? null;
  const words = fold(query).split(/\s+/).filter(Boolean);
  const visible = open
    ? options.filter((option) => matches(option, words)).slice(0, SHOWN)
    : [];
  const close = () => {
    setOpen(false);
    setQuery("");
  };
  const choose = (next: string | null) => {
    if (next !== value) setValue(next);
    close();
  };
  return (
    <>
      <PickerField
        text={chosen?.label ?? placeholder}
        filled={chosen !== null}
        icon="chevron-down"
        label={label}
        disabled={disabled}
        invalid={invalid}
        onPress={() => {
          // Else it comes back after the choice, over what the choice brings.
          Keyboard.dismiss();
          setOpen(true);
        }}
        style={style}
      />
      <ChoiceSheet
        open={open}
        title={label}
        options={visible}
        value={value}
        query={query}
        onQuery={setQuery}
        searchPlaceholder={searchPlaceholder}
        emptyText={emptyText}
        clearLabel={
          clearable && chosen && words.length === 0 ? clearLabel : undefined
        }
        onChoose={choose}
        onClose={close}
      />
    </>
  );
}
