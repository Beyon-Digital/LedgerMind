import { Popover as PopoverPrimitive } from "radix-ui";
import * as React from "react";

import { PickerClearRow, PickerEmpty, PickerPanel, PickerRow, PickerTrigger } from "./picker-parts";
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
  /**
   * The chosen option's `value`, or `null` for none, when the caller holds it.
   * Leave it out and the combobox holds its own, starting at `defaultValue`.
   */
  value?: string | null;
  defaultValue?: string | null;
  onValueChange?: (value: string | null) => void;
  placeholder?: string;
  searchPlaceholder?: string;
  emptyText?: string;
  id?: string;
  "aria-label"?: string;
  "aria-labelledby"?: string;
  "aria-describedby"?: string;
  disabled?: boolean;
  invalid?: boolean;
  /** Allow clearing back to nothing. */
  clearable?: boolean;
  className?: string;
}

function fold(text: string): string {
  return text.normalize("NFKD").toLowerCase();
}

/** Every word typed must appear somewhere in the option's label, detail or keywords. */
function matches(option: ComboboxOption, words: readonly string[]): boolean {
  if (words.length === 0) return true;
  const haystack = fold([option.label, option.detail ?? "", ...(option.keywords ?? [])].join(" "));
  return words.every((word) => haystack.includes(word));
}

/**
 * One choice from a list that is already in hand and too long to scan (a
 * `Select` with a search box). It is built from the same parts as
 * `EntityPicker`, which is the one to use when the rows come from a search
 * request. Type to narrow, arrow keys move, Enter chooses, Esc closes.
 */
export function Combobox({
  options,
  value: valueProp,
  defaultValue = null,
  onValueChange,
  placeholder = "Select",
  searchPlaceholder = "Search",
  emptyText = "No matches",
  id,
  disabled,
  invalid,
  clearable,
  className,
  ...aria
}: ComboboxProps) {
  const [value, setValue] = useControllable<string | null>(valueProp, defaultValue, onValueChange);
  const [open, setOpen] = React.useState(false);
  const [query, setQuery] = React.useState("");
  const chosen = options.find((option) => option.value === value) ?? null;
  const words = fold(query).split(/\s+/).filter(Boolean);
  const visible = options.filter((option) => matches(option, words));

  const choose = (next: string | null) => {
    if (next !== value) setValue(next);
    setOpen(false);
    setQuery("");
  };

  return (
    <PopoverPrimitive.Root
      open={open}
      onOpenChange={(next) => {
        setOpen(next);
        if (!next) setQuery("");
      }}
    >
      <PopoverPrimitive.Trigger asChild>
        <PickerTrigger
          slot="combobox"
          id={id}
          open={open}
          invalid={invalid}
          filled={chosen !== null}
          disabled={disabled}
          className={className}
          {...aria}
        >
          {chosen ? chosen.label : placeholder}
        </PickerTrigger>
      </PopoverPrimitive.Trigger>
      <PickerPanel
        slot="combobox"
        label={placeholder}
        query={query}
        onQueryChange={setQuery}
        searchPlaceholder={searchPlaceholder}
        initialValue={chosen?.value}
      >
        {visible.length === 0 ? <PickerEmpty>{emptyText}</PickerEmpty> : null}
        {clearable && chosen && words.length === 0 ? (
          <PickerClearRow onSelect={() => choose(null)} />
        ) : null}
        {visible.map((option) => (
          <PickerRow
            key={option.value}
            value={option.value}
            label={option.label}
            detail={option.detail}
            chosen={option.value === value}
            disabled={option.disabled}
            onSelect={() => choose(option.value)}
          />
        ))}
      </PickerPanel>
    </PopoverPrimitive.Root>
  );
}
