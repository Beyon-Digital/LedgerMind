import * as React from "react";

import { cn } from "../lib/utils";
import { Text } from "./surface";
import { SearchField, Select, TextField } from "./input";
import { Checkbox, Switch } from "./checkbox";
import { Segmented, SegmentedControl } from "./tabs";

type ControlProps = {
  id?: string;
  "aria-describedby"?: string;
  "aria-labelledby"?: string;
  "aria-invalid"?: React.AriaAttributes["aria-invalid"];
  "aria-required"?: React.AriaAttributes["aria-required"];
};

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
  const generatedId = React.useId();
  const items = React.Children.toArray(children);
  const child =
    items.length === 1 && React.isValidElement<ControlProps>(items[0]) ? items[0] : null;
  const labelable =
    child &&
    (child.type === "input" ||
      child.type === "select" ||
      child.type === "textarea" ||
      child.type === TextField ||
      child.type === SearchField ||
      child.type === Select ||
      child.type === Checkbox ||
      child.type === Switch);
  const grouped = child && (child.type === Segmented || child.type === SegmentedControl);
  const controlId = labelable ? (child.props.id ?? htmlFor ?? `${generatedId}-control`) : undefined;
  const labelId = `${generatedId}-label`;
  const descriptionId = error || hint ? `${generatedId}-description` : undefined;
  const control =
    child && (labelable || grouped)
      ? React.cloneElement(child, {
          ...(labelable
            ? { id: controlId }
            : {
                "aria-labelledby": [child.props["aria-labelledby"], labelId]
                  .filter(Boolean)
                  .join(" "),
              }),
          "aria-describedby":
            [child.props["aria-describedby"], descriptionId].filter(Boolean).join(" ") || undefined,
          "aria-invalid": error ? true : child.props["aria-invalid"],
          "aria-required": required ? true : child.props["aria-required"],
        })
      : children;
  return (
    <div
      className={cn("fu-reset", className)}
      style={{ display: "flex", flexDirection: "column", gap: 6, ...style }}
      {...props}
    >
      <Text
        as={labelable || htmlFor ? "label" : "span"}
        id={labelId}
        variant="smallMedium"
        color="primary"
        htmlFor={htmlFor ?? controlId}
      >
        {label}
        {required ? (
          <span aria-hidden="true" style={{ color: "var(--lm-danger-default)", marginLeft: 2 }}>
            *
          </span>
        ) : null}
      </Text>
      {control}
      {error ? (
        <Text
          id={descriptionId}
          variant="caption"
          color="primary"
          style={{ color: "var(--lm-danger-default)" }}
        >
          {error}
        </Text>
      ) : hint ? (
        <Text id={descriptionId} variant="caption" color="tertiary">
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
