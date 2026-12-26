import { Popover as PopoverPrimitive } from "radix-ui";
import * as React from "react";

import {
  PickerClearRow,
  PickerEmpty,
  PickerError,
  PickerLoading,
  PickerPanel,
  PickerRow,
  PickerTrigger,
} from "./picker-parts";

export interface PickerItem {
  id: string;
  /** What the user sees and searches. Never an identifier. */
  label: string;
  /** A second line (for example an email or a role). */
  detail?: string;
}

export interface EntityPickerProps<T extends PickerItem> {
  value: T | null;
  onChange: (item: T | null) => void;
  /**
   * Fetch matches for `query` (empty on open: return the recent or first page).
   * Throw to show the error state. Honour `signal` to drop stale requests.
   */
  search: (query: string, signal: AbortSignal) => Promise<T[]>;
  placeholder?: string;
  searchPlaceholder?: string;
  emptyText?: string;
  id?: string;
  "aria-label"?: string;
  "aria-describedby"?: string;
  disabled?: boolean;
  invalid?: boolean;
  /** Allow clearing back to nothing. */
  clearable?: boolean;
  /** An action under the list, for example "Add a vendor". */
  footer?: React.ReactNode;
  className?: string;
}

const DEBOUNCE_MS = 200;

/**
 * One searchable picker for customers, vendors, employees, items and accounts.
 * It shows names, supports the keyboard (cmdk), never requires typing or
 * showing an identifier, and has loading, empty and error states.
 */
export function EntityPicker<T extends PickerItem>({
  value,
  onChange,
  search,
  placeholder = "Select",
  searchPlaceholder = "Search",
  emptyText = "No matches",
  id,
  disabled,
  invalid,
  clearable,
  footer,
  className,
  ...aria
}: EntityPickerProps<T>) {
  const [open, setOpen] = React.useState(false);
  const [query, setQuery] = React.useState("");
  const [items, setItems] = React.useState<T[]>([]);
  const [state, setState] = React.useState<"idle" | "loading" | "error">("idle");
  const [attempt, setAttempt] = React.useState(0);
  const searchRef = React.useRef(search);
  searchRef.current = search;

  React.useEffect(() => {
    if (!open) return;
    const controller = new AbortController();
    setState("loading");
    const timer = setTimeout(
      () => {
        searchRef
          .current(query.trim(), controller.signal)
          .then((found) => {
            if (controller.signal.aborted) return;
            setItems(found);
            setState("idle");
          })
          .catch(() => {
            if (controller.signal.aborted) return;
            setState("error");
          });
      },
      query === "" ? 0 : DEBOUNCE_MS,
    );
    return () => {
      clearTimeout(timer);
      controller.abort();
    };
  }, [open, query, attempt]);

  const choose = (item: T | null) => {
    onChange(item);
    setOpen(false);
    setQuery("");
  };

  return (
    <PopoverPrimitive.Root open={open} onOpenChange={setOpen}>
      <PopoverPrimitive.Trigger asChild>
        <PickerTrigger
          slot="entity-picker"
          id={id}
          open={open}
          invalid={invalid}
          filled={value !== null}
          disabled={disabled}
          className={className}
          {...aria}
        >
          {value ? value.label : placeholder}
        </PickerTrigger>
      </PopoverPrimitive.Trigger>
      <PickerPanel
        slot="entity-picker"
        label={placeholder}
        query={query}
        onQueryChange={setQuery}
        searchPlaceholder={searchPlaceholder}
        footer={footer}
      >
        {state === "loading" && items.length === 0 ? <PickerLoading /> : null}
        {state === "error" ? <PickerError onRetry={() => setAttempt((n) => n + 1)} /> : null}
        {state === "idle" && items.length === 0 ? <PickerEmpty>{emptyText}</PickerEmpty> : null}
        {clearable && value ? <PickerClearRow onSelect={() => choose(null)} /> : null}
        {state !== "error"
          ? items.map((item) => (
              <PickerRow
                key={item.id}
                value={item.id}
                label={item.label}
                detail={item.detail}
                chosen={value?.id === item.id}
                onSelect={() => choose(item)}
              />
            ))
          : null}
      </PickerPanel>
    </PopoverPrimitive.Root>
  );
}
