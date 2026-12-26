import { Check, ChevronDown, Loader2 } from "../icons";
import { Command } from "cmdk";
import { Popover as PopoverPrimitive } from "radix-ui";
import * as React from "react";

import { cn } from "../lib/utils";

/**
 * The parts `EntityPicker` (rows fetched by a search) and `Combobox` (rows given
 * up front) are both built from: the closed control, the popover with its
 * search box and list (cmdk: arrow keys move, Enter chooses), and the rows.
 * Internal to the kit; screens use the two pickers.
 */

export interface PickerTriggerProps
  extends Omit<React.ComponentPropsWithoutRef<"button">, "type" | "role"> {
  /** The `data-slot` of the control; the popover takes `<slot>-content`. */
  slot: string;
  open: boolean;
  invalid?: boolean;
  /** Something is chosen: the text is full strength, not placeholder grey. */
  filled: boolean;
}

/** The closed control: the chosen name or the placeholder, and a chevron. */
export const PickerTrigger = React.forwardRef<HTMLButtonElement, PickerTriggerProps>(
  function PickerTrigger({ slot, open, invalid, filled, className, children, ...props }, ref) {
    return (
      <button
        // Radix passes its own trigger attributes through `props`; the ones set
        // below are the picker's and come last so they hold.
        {...props}
        ref={ref}
        type="button"
        role="combobox"
        aria-expanded={open}
        aria-haspopup="listbox"
        aria-invalid={invalid || undefined}
        data-slot={slot}
        className={cn(
          "flex h-10 w-full items-center justify-between gap-2 rounded-control border bg-surface px-4 text-left text-base",
          "disabled:cursor-not-allowed disabled:opacity-50",
          invalid ? "border-danger" : "border-border-strong",
          filled ? "text-text" : "text-text-3",
          className,
        )}
      >
        <span className="truncate">{children}</span>
        <ChevronDown className="size-4 shrink-0 text-text-2 stroke-icon" />
      </button>
    );
  },
);

export interface PickerPanelProps {
  slot: string;
  /** The list's accessible name. */
  label: string;
  query: string;
  onQueryChange: (query: string) => void;
  searchPlaceholder: string;
  /**
   * The row the arrow keys start on when the popover opens: the current
   * choice's `value`. Without it they start on the first row.
   */
  initialValue?: string;
  /** An action under the list. */
  footer?: React.ReactNode;
  /** The rows and status lines. */
  children: React.ReactNode;
}

/** The popover: a search box over a scrolling list. The caller filters the rows. */
export function PickerPanel({
  slot,
  label,
  query,
  onQueryChange,
  searchPlaceholder,
  initialValue,
  footer,
  children,
}: PickerPanelProps) {
  return (
    <PopoverPrimitive.Portal>
      <PopoverPrimitive.Content
        align="start"
        sideOffset={4}
        collisionPadding={16}
        data-slot={`${slot}-content`}
        className="motion-fade-in z-50 w-popover rounded-md border border-border-strong bg-surface shadow-overlay"
      >
        <Command shouldFilter={false} label={label} defaultValue={initialValue}>
          <Command.Input
            value={query}
            onValueChange={onQueryChange}
            placeholder={searchPlaceholder}
            // Preflight is not loaded, so an input keeps the browser's own border
            // unless every side is set: only the bottom rule shows.
            className="h-10 w-full border-0 border-b border-border bg-transparent px-3 text-base text-text placeholder:text-text-3 outline-none"
          />
          <Command.List className="max-h-list overflow-y-auto p-1">{children}</Command.List>
          {footer ? <div className="border-t border-border p-1">{footer}</div> : null}
        </Command>
      </PopoverPrimitive.Content>
    </PopoverPrimitive.Portal>
  );
}

/** Shown in the list while the first rows are on their way. */
export function PickerLoading() {
  return (
    <div className="flex items-center gap-2 px-3 py-3 text-sm text-text-2">
      <Loader2 className="motion-spin size-4 stroke-icon" aria-hidden="true" />
      Searching
    </div>
  );
}

/** Shown in the list when the rows could not be read, with a way to retry. */
export function PickerError({ onRetry }: { onRetry: () => void }) {
  return (
    <div
      role="alert"
      className="flex items-center justify-between gap-2 px-3 py-3 text-sm text-danger"
    >
      <span>Couldn’t load results.</span>
      <button
        type="button"
        className="rounded-md px-2 py-1 text-sm font-medium text-text hover:bg-surface-2"
        onClick={onRetry}
      >
        Try again
      </button>
    </div>
  );
}

/** Shown in the list when nothing matches. */
export function PickerEmpty({ children }: { children: React.ReactNode }) {
  return <Command.Empty className="px-3 py-3 text-sm text-text-2">{children}</Command.Empty>;
}

/** The row that clears the choice back to nothing. */
export function PickerClearRow({ onSelect }: { onSelect: () => void }) {
  return (
    <Command.Item
      value="__clear"
      onSelect={onSelect}
      className="flex h-9 cursor-pointer items-center rounded-md px-3 text-sm text-text-2 data-[selected=true]:bg-surface-2"
    >
      Clear selection
    </Command.Item>
  );
}

export interface PickerRowProps {
  /** Unique in the list. Never shown. */
  value: string;
  label: string;
  /** A second line (for example an email or a role). */
  detail?: string;
  /** This is the current choice: it carries a check mark. */
  chosen: boolean;
  disabled?: boolean;
  onSelect: () => void;
}

/** One choice: its name, an optional second line, and a check when it is the current one. */
export function PickerRow({ value, label, detail, chosen, disabled, onSelect }: PickerRowProps) {
  return (
    <Command.Item
      value={value}
      disabled={disabled}
      onSelect={onSelect}
      className="flex min-h-9 cursor-pointer items-center justify-between gap-2 rounded-md px-3 py-1 text-sm text-text data-[disabled=true]:cursor-not-allowed data-[disabled=true]:opacity-50 data-[selected=true]:bg-surface-2"
    >
      <span className="flex min-w-0 flex-col">
        <span className="truncate">{label}</span>
        {detail ? <span className="truncate text-xs text-text-3">{detail}</span> : null}
      </span>
      {chosen ? <Check className="size-4 shrink-0 stroke-icon" aria-label="Selected" /> : null}
    </Command.Item>
  );
}
