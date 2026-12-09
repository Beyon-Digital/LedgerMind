import { Check, ChevronDown, Loader2 } from "../icons";
import { Command } from "cmdk";
import { Popover as PopoverPrimitive } from "radix-ui";
import * as React from "react";

import { cn } from "../lib/utils";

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
        <button
          type="button"
          id={id}
          role="combobox"
          aria-expanded={open}
          aria-haspopup="listbox"
          aria-invalid={invalid || undefined}
          disabled={disabled}
          data-slot="entity-picker"
          className={cn(
            "flex h-10 w-full items-center justify-between gap-2 rounded-control border bg-surface px-4 text-left text-base",
            "disabled:cursor-not-allowed disabled:opacity-50",
            invalid ? "border-danger" : "border-border-strong",
            value ? "text-text" : "text-text-3",
            className,
          )}
          {...aria}
        >
          <span className="truncate">{value ? value.label : placeholder}</span>
          <ChevronDown className="size-4 shrink-0 text-text-2 stroke-icon" />
        </button>
      </PopoverPrimitive.Trigger>
      <PopoverPrimitive.Portal>
        <PopoverPrimitive.Content
          align="start"
          sideOffset={4}
          data-slot="entity-picker-content"
          className="motion-fade-in z-50 w-80 max-w-full rounded-md border border-border-strong bg-surface shadow-overlay"
        >
          <Command shouldFilter={false} label={placeholder}>
            <Command.Input
              value={query}
              onValueChange={setQuery}
              placeholder={searchPlaceholder}
              className="h-10 w-full border-b border-border bg-transparent px-3 text-base text-text placeholder:text-text-3 outline-none"
            />
            <Command.List className="max-h-72 overflow-y-auto p-1">
              {state === "loading" && items.length === 0 ? (
                <div className="flex items-center gap-2 px-3 py-3 text-sm text-text-2">
                  <Loader2 className="size-4 animate-spin stroke-icon" aria-hidden="true" />
                  Searching
                </div>
              ) : null}
              {state === "error" ? (
                <div
                  role="alert"
                  className="flex items-center justify-between gap-2 px-3 py-3 text-sm text-danger"
                >
                  <span>Couldn’t load results.</span>
                  <button
                    type="button"
                    className="rounded-md px-2 py-1 text-sm font-medium text-text hover:bg-surface-2"
                    onClick={() => setAttempt((n) => n + 1)}
                  >
                    Try again
                  </button>
                </div>
              ) : null}
              {state === "idle" && items.length === 0 ? (
                <Command.Empty className="px-3 py-3 text-sm text-text-2">{emptyText}</Command.Empty>
              ) : null}
              {clearable && value ? (
                <Command.Item
                  value="__clear"
                  onSelect={() => choose(null)}
                  className="flex h-9 cursor-pointer items-center rounded-md px-3 text-sm text-text-2 data-[selected=true]:bg-surface-2"
                >
                  Clear selection
                </Command.Item>
              ) : null}
              {state !== "error"
                ? items.map((item) => (
                    <Command.Item
                      key={item.id}
                      value={item.id}
                      onSelect={() => choose(item)}
                      className="flex min-h-9 cursor-pointer items-center justify-between gap-2 rounded-md px-3 py-1 text-sm text-text data-[selected=true]:bg-surface-2"
                    >
                      <span className="flex min-w-0 flex-col">
                        <span className="truncate">{item.label}</span>
                        {item.detail ? (
                          <span className="truncate text-xs text-text-3">{item.detail}</span>
                        ) : null}
                      </span>
                      {value?.id === item.id ? (
                        <Check className="size-4 shrink-0 stroke-icon" aria-label="Selected" />
                      ) : null}
                    </Command.Item>
                  ))
                : null}
            </Command.List>
            {footer ? <div className="border-t border-border p-1">{footer}</div> : null}
          </Command>
        </PopoverPrimitive.Content>
      </PopoverPrimitive.Portal>
    </PopoverPrimitive.Root>
  );
}
