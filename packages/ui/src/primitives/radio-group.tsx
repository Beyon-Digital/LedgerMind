import { Check } from "lucide-react";
import { RadioGroup as RadioGroupPrimitive } from "radix-ui";
import * as React from "react";

import { cn } from "../lib/utils";

/** A single choice among a few options (Radix): arrow keys move and select,
 * Tab enters and leaves the group once. Name the group with a `fieldset` and
 * `legend`, or with `aria-label`. */
export const RadioGroup = React.forwardRef<
  React.ComponentRef<typeof RadioGroupPrimitive.Root>,
  React.ComponentPropsWithoutRef<typeof RadioGroupPrimitive.Root>
>(function RadioGroup({ className, ...props }, ref) {
  return (
    <RadioGroupPrimitive.Root
      ref={ref}
      data-slot="radio-group"
      className={cn("flex flex-col gap-3", className)}
      {...props}
    />
  );
});

export interface RadioOptionProps
  extends Omit<React.ComponentPropsWithoutRef<typeof RadioGroupPrimitive.Item>, "children"> {
  /** What the option is, sm/500. */
  title: string;
  /** What choosing it means, in a sentence. */
  description?: string;
}

/** One option: a bordered row (radius 8) that reads title then description. The
 * chosen option has the accent border and a check mark, so the choice never
 * rests on colour alone. */
export const RadioOption = React.forwardRef<
  React.ComponentRef<typeof RadioGroupPrimitive.Item>,
  RadioOptionProps
>(function RadioOption({ title, description, className, ...props }, ref) {
  return (
    <RadioGroupPrimitive.Item
      ref={ref}
      data-slot="radio-option"
      className={cn(
        "flex w-full items-start justify-between gap-3 rounded-md border border-border-strong bg-surface p-3 text-left",
        "hover:bg-surface-2 data-[state=checked]:border-accent",
        "disabled:cursor-not-allowed disabled:opacity-50 disabled:hover:bg-surface",
        className,
      )}
      {...props}
    >
      <span className="flex min-w-0 flex-col gap-1">
        <span className="text-sm font-medium text-text">{title}</span>
        {description ? <span className="text-sm text-text-2">{description}</span> : null}
      </span>
      <span aria-hidden="true" className="flex size-5 shrink-0 items-center justify-center">
        <RadioGroupPrimitive.Indicator>
          <Check className="size-4 text-accent stroke-icon" />
        </RadioGroupPrimitive.Indicator>
      </span>
    </RadioGroupPrimitive.Item>
  );
});
