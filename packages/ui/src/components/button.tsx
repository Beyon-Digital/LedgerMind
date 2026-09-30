import * as React from "react";

import { cn } from "../lib/utils";
import { Icon } from "./icon";
import type { IconName } from "@finops/icons";

export type ButtonVariant = "primary" | "secondary" | "ghost" | "danger";
export type ButtonSize = "sm" | "md" | "lg";

export interface ButtonProps extends React.ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: ButtonVariant;
  size?: ButtonSize;
  /** Full-width row (drawer / mobile CTAs). */
  block?: boolean;
  /** Left icon from the shared Figma glyph set. */
  icon?: IconName;
  /** Show a spinner and disable interaction while work is in flight. */
  loading?: boolean;
}

/**
 * Button — Figma atom (Style × Size): primary/secondary/ghost/danger,
 * sm 32 / md 36 / lg 40 heights, 12px radius, 12/18 Medium label.
 */
export const Button = React.forwardRef<HTMLButtonElement, ButtonProps>(
  (
    {
      className,
      variant = "primary",
      size = "md",
      block = false,
      icon,
      loading = false,
      disabled,
      type = "button",
      children,
      ...props
    },
    ref,
  ) => {
    return (
      <button
        ref={ref}
        type={type}
        disabled={disabled || loading}
        className={cn(
          "fu-reset fu-btn fu-focusable",
          `fu-btn--${variant}`,
          `fu-btn--${size}`,
          block && "fu-btn--block",
          className,
        )}
        {...props}
      >
        {loading ? (
          <SpinnerGlyph />
        ) : icon ? (
          <Icon name={icon} size={16} />
        ) : null}
        {children}
      </button>
    );
  },
);
Button.displayName = "Button";

export interface IconButtonProps extends React.ButtonHTMLAttributes<HTMLButtonElement> {
  icon: IconName;
  /** Accessible name — icon-only buttons must announce themselves. */
  "aria-label": string;
  variant?: "secondary" | "ghost";
  size?: ButtonSize;
  iconSize?: number;
}

/** IconButton — Figma atom (sm 32 / md 36 / lg 40, 12px radius, 18px icon). */
export const IconButton = React.forwardRef<HTMLButtonElement, IconButtonProps>(
  (
    { className, icon, variant = "secondary", size = "md", iconSize = 18, type = "button", ...props },
    ref,
  ) => {
    return (
      <button
        ref={ref}
        type={type}
        className={cn(
          "fu-reset fu-iconbtn fu-focusable",
          `fu-iconbtn--${variant}`,
          `fu-iconbtn--${size}`,
          className,
        )}
        {...props}
      >
        <Icon name={icon} size={iconSize} />
      </button>
    );
  },
);
IconButton.displayName = "IconButton";

function SpinnerGlyph(): React.JSX.Element {
  return (
    <svg className="fu-spinner" width="14" height="14" viewBox="0 0 14 14" fill="none" aria-hidden>
      <circle cx="7" cy="7" r="5.5" stroke="currentColor" strokeOpacity="0.3" strokeWidth="2" />
      <path
        d="M12.5 7a5.5 5.5 0 0 0-5.5-5.5"
        stroke="currentColor"
        strokeWidth="2"
        strokeLinecap="round"
      />
    </svg>
  );
}
