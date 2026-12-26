import { Check, Minus } from "../icons";
import { Checkbox as CheckboxPrimitive } from "radix-ui";
import * as React from "react";

import { cn } from "../lib/utils";

export type CheckboxProps = React.ComponentPropsWithoutRef<typeof CheckboxPrimitive.Root>;

/**
 * A checkbox (Radix): `checked` is `true`, `false` or `"indeterminate"` (some of
 * a list is chosen), held by the caller or, with `defaultChecked`, by the box.
 * Space toggles it. The box is 20px inside a 40px target (44px on a touch
 * screen); a check or a dash marks the state, so it never rests on colour
 * alone. Name it with a `Label` (`htmlFor`) or `aria-label`.
 */
export const Checkbox = React.forwardRef<
  React.ComponentRef<typeof CheckboxPrimitive.Root>,
  CheckboxProps
>(function Checkbox({ className, ...props }, ref) {
  return (
    <CheckboxPrimitive.Root
      ref={ref}
      data-slot="checkbox"
      className={cn(
        "group inline-flex size-10 shrink-0 items-center justify-center rounded-md border-0 bg-transparent p-0",
        "hover:bg-surface-2 pointer-coarse:size-11",
        "disabled:cursor-not-allowed disabled:opacity-50 disabled:hover:bg-transparent",
        className,
      )}
      {...props}
    >
      <span
        aria-hidden="true"
        className={cn(
          "flex size-5 items-center justify-center rounded-md border border-border-strong bg-surface text-accent-fg",
          "transition-colors duration-150 ease-out",
          "group-data-[state=checked]:border-accent group-data-[state=checked]:bg-accent",
          "group-data-[state=indeterminate]:border-accent group-data-[state=indeterminate]:bg-accent",
        )}
      >
        <CheckboxPrimitive.Indicator className="flex items-center justify-center">
          <Check className="size-4 stroke-icon group-data-[state=indeterminate]:hidden" />
          <Minus className="hidden size-4 stroke-icon group-data-[state=indeterminate]:block" />
        </CheckboxPrimitive.Indicator>
      </span>
    </CheckboxPrimitive.Root>
  );
});
