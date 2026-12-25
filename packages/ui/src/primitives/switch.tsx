import { Switch as SwitchPrimitive } from "radix-ui";
import * as React from "react";

import { cn } from "../lib/utils";

export type SwitchProps = React.ComponentPropsWithoutRef<typeof SwitchPrimitive.Root>;

/**
 * An on/off setting that takes effect at once (Radix): `checked` held by the
 * caller, or `defaultChecked` held by the switch. Space and Enter toggle it. The
 * track is 44 by 24px inside a 40px target (44px on a touch screen); the thumb's
 * side marks the state, so it never rests on colour alone, and it crosses on the
 * `lively` spring (ADR-0013). Name it with a `Label` (`htmlFor`) or `aria-label`.
 */
export const Switch = React.forwardRef<
  React.ComponentRef<typeof SwitchPrimitive.Root>,
  SwitchProps
>(function Switch({ className, ...props }, ref) {
  return (
    <SwitchPrimitive.Root
      ref={ref}
      data-slot="switch"
      className={cn(
        "group inline-flex h-10 w-11 shrink-0 items-center rounded-full border-0 bg-transparent p-0",
        "pointer-coarse:h-11 disabled:cursor-not-allowed disabled:opacity-50",
        className,
      )}
      {...props}
    >
      <span
        aria-hidden="true"
        className={cn(
          "flex h-6 w-11 items-center rounded-full border border-border-strong bg-surface p-px",
          "transition-colors duration-150 ease-out",
          "group-data-[state=checked]:border-accent group-data-[state=checked]:bg-accent",
        )}
      >
        <SwitchPrimitive.Thumb
          data-slot="switch-thumb"
          className="motion-switch-thumb block size-5 rounded-full bg-text-2 data-[state=checked]:translate-x-5 data-[state=checked]:bg-accent-fg"
        />
      </span>
    </SwitchPrimitive.Root>
  );
});
