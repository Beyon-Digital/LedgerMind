import { Check, ChevronDown } from "../icons";
import { Select as SelectPrimitive } from "radix-ui";
import * as React from "react";

import { cn } from "../lib/utils";

export interface SelectOption {
  value: string;
  label: string;
  /** Shown before the label, in the list and in the closed control. */
  icon?: React.ReactNode;
  disabled?: boolean;
}

export interface SelectProps {
  value: string | null;
  onValueChange: (value: string) => void;
  options: readonly SelectOption[];
  placeholder?: string;
  id?: string;
  disabled?: boolean;
  invalid?: boolean;
  "aria-label"?: string;
  "aria-describedby"?: string;
  className?: string;
}

/** Radix Select with the specification's control styling. Values must be non-empty. */
export function Select({
  value,
  onValueChange,
  options,
  placeholder = "Select",
  id,
  disabled,
  invalid,
  className,
  ...aria
}: SelectProps) {
  return (
    <SelectPrimitive.Root
      value={value ?? undefined}
      onValueChange={onValueChange}
      disabled={disabled}
    >
      <SelectPrimitive.Trigger
        id={id}
        data-slot="select"
        aria-invalid={invalid || undefined}
        className={cn(
          "flex h-10 w-full items-center justify-between gap-2 rounded-control border bg-surface px-4 text-left text-base text-text",
          "data-[placeholder]:text-text-3 disabled:cursor-not-allowed disabled:opacity-50",
          invalid ? "border-danger" : "border-border-strong",
          className,
        )}
        {...aria}
      >
        <SelectPrimitive.Value placeholder={placeholder} />
        <SelectPrimitive.Icon>
          <ChevronDown className="size-4 text-text-2 stroke-icon" />
        </SelectPrimitive.Icon>
      </SelectPrimitive.Trigger>
      <SelectPrimitive.Portal>
        <SelectPrimitive.Content
          position="popper"
          sideOffset={4}
          data-slot="select-content"
          className="motion-drop-in z-50 max-h-dvh min-w-40 overflow-hidden rounded-md border border-border-strong bg-surface shadow-overlay"
        >
          <SelectPrimitive.Viewport className="p-1">
            {options.map((option) => (
              <SelectPrimitive.Item
                key={option.value}
                value={option.value}
                disabled={option.disabled}
                data-slot="select-item"
                className="relative flex h-9 cursor-pointer select-none items-center rounded-md pl-8 pr-3 text-sm text-text outline-none data-[disabled]:opacity-50 data-[highlighted]:bg-surface-2"
              >
                <span className="absolute left-2 flex size-4 items-center justify-center">
                  <SelectPrimitive.ItemIndicator>
                    <Check className="size-4 stroke-icon" />
                  </SelectPrimitive.ItemIndicator>
                </span>
                <SelectPrimitive.ItemText>
                  <span className="inline-flex items-center gap-2">
                    {option.icon ? (
                      <span
                        aria-hidden="true"
                        className="inline-flex shrink-0 [&_svg]:size-4 [&_svg]:stroke-icon"
                      >
                        {option.icon}
                      </span>
                    ) : null}
                    {option.label}
                  </span>
                </SelectPrimitive.ItemText>
              </SelectPrimitive.Item>
            ))}
          </SelectPrimitive.Viewport>
        </SelectPrimitive.Content>
      </SelectPrimitive.Portal>
    </SelectPrimitive.Root>
  );
}
