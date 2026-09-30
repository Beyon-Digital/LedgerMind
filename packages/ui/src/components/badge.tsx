import * as React from "react";

import { cn } from "../lib/utils";
import { typography } from "@finops/design-tokens";

export type BadgeTone = "neutral" | "accent" | "success" | "warning" | "danger" | "info";

const toneVars: Record<BadgeTone, { bg: string; fg: string }> = {
  neutral: { bg: "var(--lm-surface-secondary)", fg: "var(--lm-text-secondary)" },
  accent: { bg: "var(--lm-accent-subtle)", fg: "var(--lm-accent-strong)" },
  success: { bg: "var(--lm-positive-subtle)", fg: "var(--lm-positive-default)" },
  warning: { bg: "var(--lm-warning-subtle)", fg: "var(--lm-warning-default)" },
  danger: { bg: "var(--lm-danger-subtle)", fg: "var(--lm-danger-default)" },
  info: { bg: "var(--lm-info-subtle)", fg: "var(--lm-info-default)" },
};

export interface BadgeProps extends React.HTMLAttributes<HTMLSpanElement> {
  tone?: BadgeTone;
}

/** Badge — Figma atom: h24 px8 centered, 11/16 Medium +1% tracking,
 * tones neutral/accent/success/warning/danger/info. */
export function Badge({ tone = "neutral", className, style, children, ...props }: BadgeProps) {
  const colors = toneVars[tone];
  return (
    <span
      className={cn("fu-reset", className)}
      style={{
        display: "inline-flex",
        alignItems: "center",
        justifyContent: "center",
        gap: 4,
        height: 24,
        padding: "0 8px",
        borderRadius: 999,
        background: colors.bg,
        color: colors.fg,
        fontSize: typography.caption.fontSize,
        lineHeight: `${typography.caption.lineHeight}px`,
        fontWeight: typography.caption.fontWeight,
        letterSpacing: `${typography.caption.letterSpacing}px`,
        whiteSpace: "nowrap",
        ...style,
      }}
      {...props}
    >
      {children}
    </span>
  );
}

export type AvatarTone = "neutral" | "accent";
export type AvatarSize = "sm" | "md" | "lg";

const avatarSizes: Record<AvatarSize, number> = { sm: 28, md: 32, lg: 40 };
const avatarToneVars: Record<AvatarTone, { bg: string; fg: string }> = {
  neutral: { bg: "var(--lm-surface-secondary)", fg: "var(--lm-text-primary)" },
  accent: { bg: "var(--lm-accent-subtle)", fg: "var(--lm-accent-strong)" },
};

export interface AvatarProps extends React.HTMLAttributes<HTMLSpanElement> {
  /** Up-to-2-letter monogram (e.g. "JS", "BD"). */
  initials: string;
  size?: AvatarSize;
  tone?: AvatarTone;
}

/** Avatar — Figma atom: 28/32/40 circle, neutral or accent tone. */
export function Avatar({
  initials,
  size = "md",
  tone = "neutral",
  className,
  style,
  ...props
}: AvatarProps) {
  const colors = avatarToneVars[tone];
  const dim = avatarSizes[size];
  return (
    <span
      className={cn("fu-reset", className)}
      style={{
        display: "inline-flex",
        alignItems: "center",
        justifyContent: "center",
        width: dim,
        height: dim,
        borderRadius: 999,
        background: colors.bg,
        color: colors.fg,
        fontSize: 11,
        lineHeight: "16px",
        fontWeight: 500,
        letterSpacing: "0.5px",
        flex: "none",
        userSelect: "none",
        ...style,
      }}
      {...props}
    >
      {initials}
    </span>
  );
}
