import * as React from "react";

import { cn } from "../lib/utils";
import { radius, typography, type TypeToken } from "@finops/design-tokens";
import { formatMoney } from "@finops/api-client";

export type SurfaceTone = "primary" | "secondary" | "elevated" | "selected" | "subtle";
export type SurfaceRadius = "md" | "lg" | "xl" | "2xl" | "3xl" | "full";

const toneVar: Record<SurfaceTone, string> = {
  primary: "var(--lm-surface-primary)",
  secondary: "var(--lm-surface-secondary)",
  elevated: "var(--lm-surface-elevated)",
  selected: "var(--lm-surface-selected)",
  subtle: "var(--lm-bg-subtle)",
};
/** The shared specification has two corners: 8 for cards and controls, 12 for
 * large containers (full is for avatars and badges). The older names fold on. */
const radiusValue: Record<SurfaceRadius, number> = {
  md: radius.sm,
  lg: radius.sm,
  xl: radius.md,
  "2xl": radius.md,
  "3xl": radius.md,
  full: radius.full,
};

export interface SurfaceProps extends React.HTMLAttributes<HTMLDivElement> {
  tone?: SurfaceTone;
  radius?: SurfaceRadius;
  /** Draw the 1px border/default outline. */
  bordered?: boolean;
  /** Elevation level: none | sm | md | lg | xl. */
  elevation?: "none" | "sm" | "md" | "lg" | "xl";
}

/** Surface — the card primitive: tone + radius + border + shadow per Figma. */
export function Surface({
  tone = "primary",
  radius: r = "2xl",
  bordered = false,
  elevation = "none",
  className,
  style,
  ...props
}: SurfaceProps) {
  return (
    <div
      className={cn("fu-reset", className)}
      style={{
        background: toneVar[tone],
        borderRadius: radiusValue[r],
        border: bordered ? "1px solid var(--lm-border-default)" : undefined,
        boxShadow: elevation === "none" ? undefined : `var(--lm-shadow-${elevation})`,
        ...style,
      }}
      {...props}
    />
  );
}

export type TextVariant = TypeToken;
export type TextColor =
  | "primary"
  | "secondary"
  | "tertiary"
  | "inverse"
  | "accent"
  | "warning"
  | "danger"
  | "inherit";

const colorVar: Record<TextColor, string> = {
  primary: "var(--lm-text-primary)",
  secondary: "var(--lm-text-secondary)",
  tertiary: "var(--lm-text-tertiary)",
  inverse: "var(--lm-text-inverse)",
  accent: "var(--lm-accent-strong)",
  warning: "var(--lm-warning-default)",
  danger: "var(--lm-danger-default)",
  inherit: "inherit",
};

export interface TextProps extends React.HTMLAttributes<HTMLElement> {
  variant?: TextVariant;
  color?: TextColor;
  /** Element to render (span default; use p/h1/h2 for semantics). */
  as?: "span" | "p" | "h1" | "h2" | "h3" | "h4" | "label" | "div";
  /** Only valid when `as` is "label". */
  htmlFor?: string;
  /** Truncate single-line overflow. */
  truncate?: boolean;
  /** Tabular figures — required for financial amounts (AGENTS.md). */
  tabular?: boolean;
}

/** Text — type-scale atom mapped to the Figma typography tokens. */
export function Text({
  variant = "body",
  color = "primary",
  as: Tag = "span",
  truncate = false,
  tabular = false,
  className,
  style,
  htmlFor,
  ...props
}: TextProps) {
  const t = typography[variant];
  return (
    <Tag
      htmlFor={htmlFor}
      className={cn("fu-reset", className)}
      style={{
        fontSize: t.fontSize,
        lineHeight: `${t.lineHeight}px`,
        fontWeight: t.fontWeight,
        letterSpacing: t.letterSpacing ? `${t.letterSpacing}px` : undefined,
        color: colorVar[color],
        fontVariantNumeric: tabular ? "tabular-nums" : undefined,
        ...(truncate
          ? { overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap", display: "block" }
          : {}),
        ...style,
      }}
      {...props}
    />
  );
}

export interface MoneyTextProps extends Omit<TextProps, "children" | "tabular"> {
  /** Monetary_String — exact decimal, never a JS number. */
  amount: string;
  /** ISO currency code of the amount (`null` while it is unknown). When given,
   * the amount is written by `formatMoney`; when omitted it is shown as is. */
  currency?: string | null;
}

/** MoneyText — Monetary_String rendering with tabular numerals. Amounts
 * never pass through a float; sign stays part of the string. */
export function MoneyText({
  amount,
  currency,
  variant = "strong",
  color = "primary",
  style,
  ...props
}: MoneyTextProps) {
  // Signed zero arrives from the wire for rows that are exactly zero —
  // display the unsigned form (a nonzero sign is preserved verbatim).
  const display =
    currency === undefined ? amount.replace(/^-(?=0+(\.0+)?$)/, "") : formatMoney(amount, currency);
  const t = typography[variant];
  return (
    <span
      className="fu-reset"
      style={{
        fontSize: t.fontSize,
        lineHeight: `${t.lineHeight}px`,
        fontWeight: t.fontWeight,
        color: colorVar[color],
        fontVariantNumeric: "tabular-nums",
        fontFeatureSettings: '"tnum" 1',
        whiteSpace: "nowrap",
        ...style,
      }}
      {...props}
    >
      {display}
    </span>
  );
}
