import * as React from "react";
import { Check } from "lucide-react";

import { cn } from "../lib/utils";

export interface CheckboxProps extends Omit<
  React.InputHTMLAttributes<HTMLInputElement>,
  "type"
> {}

/** Checkbox — Figma atom: 20×20, 5px radius, border/strong; checked =
 * accent/default fill + inverse check glyph. */
export const Checkbox = React.forwardRef<HTMLInputElement, CheckboxProps>(
  ({ className, ...props }, ref) => {
    return (
      <span className="fu-reset" style={{ position: "relative", display: "inline-flex" }}>
        <input ref={ref} type="checkbox" className={cn("fu-checkbox", className)} {...props} />
        <Check
          size={14}
          strokeWidth={2}
          aria-hidden="true"
          className="fu-checkbox-check"
          style={{
            position: "absolute",
            inset: 0,
            margin: "auto",
            pointerEvents: "none",
            color: "var(--lm-text-inverse)",
          }}
        />
      </span>
    );
  },
);
Checkbox.displayName = "Checkbox";

export interface SwitchProps extends Omit<React.InputHTMLAttributes<HTMLInputElement>, "type"> {}

/** Switch — 36×20 track, 16px knob; checked = accent/default. */
export const Switch = React.forwardRef<HTMLInputElement, SwitchProps>(
  ({ className, ...props }, ref) => {
    return (
      <input
        ref={ref}
        type="checkbox"
        role="switch"
        className={cn("fu-switch", className)}
        {...props}
      />
    );
  },
);
Switch.displayName = "Switch";
