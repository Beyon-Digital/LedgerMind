import * as React from "react";

import { isEmptyDate } from "../lib/empty-date";
import { cn } from "../lib/utils";
import { Icon } from "./icon";
import { sizing } from "@finops/design-tokens";

export type ControlSize = "sm" | "md" | "lg";
const controlHeights: Record<ControlSize, number> = {
  sm: sizing.controlSm,
  md: sizing.controlMd,
  /** Figma input master measures 52px (v2.0.1) — distinct from the 48px
   * action controls. */
  lg: sizing.input,
};

export interface TextFieldProps extends Omit<React.InputHTMLAttributes<HTMLInputElement>, "size"> {
  size?: ControlSize;
  /** Render the danger border + hint treatment. */
  error?: boolean;
  /** Optional left icon (16px). */
  icon?: React.ReactNode;
}

/** TextField — Figma Input atom: 12px radius, border/default, px12,
 * 14/20 text with tertiary placeholder; accent focus ring. */
export const TextField = React.forwardRef<HTMLInputElement, TextFieldProps>(
  ({ className, size = "lg", error = false, icon, style, disabled, ...props }, ref) => {
    return (
      <span
        className={cn(
          "fu-reset fu-field",
          error && "fu-field--error",
          disabled && "fu-field--disabled",
          className,
        )}
        style={{ height: controlHeights[size], ...style }}
      >
        {icon}
        <input
          ref={ref}
          disabled={disabled}
          data-empty={isEmptyDate(props.type, props.value)}
          {...props}
        />
      </span>
    );
  },
);
TextField.displayName = "TextField";

export interface SearchFieldProps extends Omit<TextFieldProps, "icon" | "type"> {}

/** SearchField — search-icon input used in the TopBar (320×40) and tables. */
export const SearchField = React.forwardRef<HTMLInputElement, SearchFieldProps>(
  ({ className, size = "lg", placeholder = "Search", ...props }, ref) => {
    return (
      <TextField
        ref={ref}
        type="search"
        size={size}
        placeholder={placeholder}
        icon={<Icon name="search" size={16} style={{ color: "var(--lm-text-tertiary)" }} />}
        className={className}
        {...props}
      />
    );
  },
);
SearchField.displayName = "SearchField";

export interface SelectProps extends Omit<React.SelectHTMLAttributes<HTMLSelectElement>, "size"> {
  size?: ControlSize;
}

/** Select — Figma Select atom: h32 r12 border px12 text 14/20 + chevron. */
export const Select = React.forwardRef<HTMLSelectElement, SelectProps>(
  ({ className, size = "sm", style, children, ...props }, ref) => {
    return (
      <span
        className="fu-reset"
        style={{ position: "relative", display: "inline-flex", alignItems: "center", minWidth: 0 }}
      >
        <select
          ref={ref}
          className={cn("fu-select", className)}
          style={{
            height: controlHeights[size],
            paddingLeft: 12,
            paddingRight: 32,
            ...style,
          }}
          {...props}
        >
          {children}
        </select>
        <Icon
          name="chevron-down"
          size={14}
          style={{
            position: "absolute",
            right: 10,
            pointerEvents: "none",
            color: "var(--lm-text-tertiary)",
          }}
        />
      </span>
    );
  },
);
Select.displayName = "Select";
