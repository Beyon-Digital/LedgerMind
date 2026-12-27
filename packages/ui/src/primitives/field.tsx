import { Label as LabelPrimitive } from "radix-ui";
import * as React from "react";

import { isEmptyDate } from "../lib/empty-date";
import { cn } from "../lib/utils";

const controlBase =
  "w-full rounded-control border bg-surface text-base text-text placeholder:text-text-3 " +
  "disabled:cursor-not-allowed disabled:opacity-50";

/** Label above the control, sm/500. A placeholder is never the label. */
export const Label = React.forwardRef<
  React.ComponentRef<typeof LabelPrimitive.Root>,
  React.ComponentPropsWithoutRef<typeof LabelPrimitive.Root>
>(function Label({ className, ...props }, ref) {
  return (
    <LabelPrimitive.Root
      ref={ref}
      data-slot="label"
      className={cn("text-sm font-medium text-text", className)}
      {...props}
    />
  );
});

export interface InputProps extends React.ComponentPropsWithoutRef<"input"> {
  invalid?: boolean;
}

/** 40px, surface fill, strong border, pill corner, base text (16px avoids iOS zoom). */
export const Input = React.forwardRef<HTMLInputElement, InputProps>(function Input(
  { className, invalid, type = "text", ...props },
  ref,
) {
  return (
    <input
      ref={ref}
      type={type}
      data-slot="input"
      aria-invalid={invalid || undefined}
      data-empty={isEmptyDate(type, props.value)}
      className={cn(
        controlBase,
        "h-10 px-4",
        invalid ? "border-danger" : "border-border-strong",
        className,
      )}
      {...props}
    />
  );
});

export interface TextareaProps extends React.ComponentPropsWithoutRef<"textarea"> {
  invalid?: boolean;
}

export const Textarea = React.forwardRef<HTMLTextAreaElement, TextareaProps>(function Textarea(
  { className, invalid, rows = 3, ...props },
  ref,
) {
  return (
    <textarea
      ref={ref}
      rows={rows}
      data-slot="textarea"
      aria-invalid={invalid || undefined}
      className={cn(
        controlBase,
        "rounded-multiline px-4 py-2",
        invalid ? "border-danger" : "border-border-strong",
        className,
      )}
      {...props}
    />
  );
});

export interface FieldProps {
  /** Visible label text. */
  label: string;
  /** Helper text under the control (xs, muted). */
  help?: string;
  /** Specific error text under the control (sm, danger). Takes the helper's place. */
  error?: string | null;
  required?: boolean;
  className?: string;
  /**
   * Render the control. It receives the id and the aria attributes that wire
   * the label, helper and error to it, so every control type is accessible
   * the same way.
   */
  children: (control: {
    id: string;
    "aria-describedby": string | undefined;
    invalid: boolean;
  }) => React.ReactNode;
}

/** Label, control, helper or error. One layout for every form. */
export function Field({ label, help, error, required, className, children }: FieldProps) {
  const id = React.useId();
  const describedBy = error ? `${id}-error` : help ? `${id}-help` : undefined;
  return (
    <div data-slot="field" className={cn("flex flex-col gap-2", className)}>
      <Label htmlFor={id}>
        {label}
        {required ? <span className="text-text-3"> (required)</span> : null}
      </Label>
      {children({ id, "aria-describedby": describedBy, invalid: Boolean(error) })}
      {error ? (
        <p id={`${id}-error`} role="alert" className="text-sm text-danger">
          {error}
        </p>
      ) : help ? (
        <p id={`${id}-help`} className="text-xs text-text-3">
          {help}
        </p>
      ) : null}
    </div>
  );
}
