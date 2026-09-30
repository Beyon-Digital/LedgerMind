import * as React from "react";

import { cn } from "../lib/utils";
import { Text } from "./surface";

export interface FormFieldProps extends React.HTMLAttributes<HTMLDivElement> {
  label: string;
  /** Control element (TextField, Select, Switch…). */
  children: React.ReactNode;
  hint?: string;
  error?: string;
  /** Required marker after the label. */
  required?: boolean;
  htmlFor?: string;
}

/** FormField — Figma molecule: 12/18 Medium label, control, and an
 * 11/16 tertiary hint (danger on error). */
export function FormField({
  label,
  children,
  hint,
  error,
  required = false,
  htmlFor,
  className,
  style,
  ...props
}: FormFieldProps) {
  return (
    <div
      className={cn("fu-reset", className)}
      style={{ display: "flex", flexDirection: "column", gap: 6, ...style }}
      {...props}
    >
      <Text as="label" variant="smallMedium" color="primary" htmlFor={htmlFor}>
        {label}
        {required ? (
          <span style={{ color: "var(--lm-danger-default)", marginLeft: 2 }}>*</span>
        ) : null}
      </Text>
      {children}
      {error ? (
        <Text variant="caption" color="primary" style={{ color: "var(--lm-danger-default)" }}>
          {error}
        </Text>
      ) : hint ? (
        <Text variant="caption" color="tertiary">
          {hint}
        </Text>
      ) : null}
    </div>
  );
}

export interface FilterBarProps extends React.HTMLAttributes<HTMLDivElement> {
  children: React.ReactNode;
}

/** FilterBar — Figma molecule: right-aligned row of search + filter +
 * period controls (tables/card headers). */
export function FilterBar({ className, style, children, ...props }: FilterBarProps) {
  return (
    <div
      className={cn("fu-reset", className)}
      style={{
        display: "flex",
        alignItems: "center",
        gap: 10,
        flexWrap: "wrap",
        ...style,
      }}
      {...props}
    >
      {children}
    </div>
  );
}
