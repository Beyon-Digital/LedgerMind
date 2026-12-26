import React, { useState } from "react";
import { Keyboard, type StyleProp, type ViewStyle } from "react-native";

import { NText, SearchField } from "../atoms";
import { ListRow } from "../molecules";
import { useTheme } from "../theme";
import { PickerField } from "./picker-field";
import { Sheet } from "./sheet";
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
 * list opens in a sheet with its search box. */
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
  const { colors } = useTheme();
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
      <Sheet open={open} title={label} onClose={close}>
        <SearchField
          value={query}
          onChangeText={setQuery}
          placeholder={searchPlaceholder}
          accessibilityLabel={searchPlaceholder}
          autoCorrect={false}
        />
        {clearable && chosen && words.length === 0 ? (
          <ListRow title={clearLabel} onPress={() => choose(null)} />
        ) : null}
        {visible.map((option) => (
          <ListRow
            key={option.value}
            title={option.label}
            subtitle={option.detail}
            status={
              option.value === value
                ? { label: "Selected", tone: "accent" }
                : undefined
            }
            onPress={option.disabled ? undefined : () => choose(option.value)}
            style={option.disabled ? { opacity: 0.5 } : undefined}
          />
        ))}
        {visible.length === 0 ? (
          <NText
            variant="small"
            color={colors.textTertiary}
            style={{ paddingVertical: 16 }}
          >
            {emptyText}
          </NText>
        ) : null}
      </Sheet>
    </>
  );
}
