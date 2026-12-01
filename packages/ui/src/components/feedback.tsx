import * as React from "react";
import { LoaderCircle } from "lucide-react";

import { cn } from "../lib/utils";

export interface DividerProps extends React.HTMLAttributes<HTMLHRElement> {
  vertical?: boolean;
}

/** Divider — Figma atom: 1px border/default rule. */
export function Divider({ vertical = false, className, style, ...props }: DividerProps) {
  return (
    <hr
      aria-hidden
      className={cn("fu-reset", className)}
      style={{
        border: "none",
        background: "var(--lm-border-default)",
        ...(vertical ? { width: 1, alignSelf: "stretch" } : { height: 1, width: "100%" }),
        ...style,
      }}
      {...props}
    />
  );
}

export interface SkeletonProps extends React.HTMLAttributes<HTMLDivElement> {
  width?: number | string;
  height?: number | string;
  radius?: number;
}

/** Skeleton — pulsing placeholder; sizing via props, tone = surface/secondary. */
export function Skeleton({ width, height = 14, radius = 8, className, style, ...props }: SkeletonProps) {
  return (
    <div
      aria-hidden
      className={cn("fu-skeleton", className)}
      style={{ width, height, borderRadius: radius, ...style }}
      {...props}
    />
  );
}

export interface SpinnerProps extends React.HTMLAttributes<HTMLSpanElement> {
  size?: number;
}

/** Spinner — accent arc, 16/20px sizes. */
export function Spinner({ size = 16, className, style, ...props }: SpinnerProps) {
  return (
    <span
      role="status"
      aria-label="Loading"
      className={cn("fu-reset", className)}
      style={{ display: "inline-flex", ...style }}
      {...props}
    >
      <LoaderCircle
        className="fu-spinner"
        size={size}
        strokeWidth={1.5}
        color="var(--lm-accent-default)"
        aria-hidden="true"
      />
    </span>
  );
}
