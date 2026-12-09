import * as React from "react";

import { cn } from "../lib/utils";
import { Icon } from "./icon";
import { Text } from "./surface";
import type { IconName } from "@finops/icons";

export type NoticeTone = "info" | "positive" | "warning" | "danger" | "neutral";

const noticeVars: Record<NoticeTone, { bg: string; fg: string; icon: IconName }> = {
  info: { bg: "var(--lm-info-subtle)", fg: "var(--lm-info-default)", icon: "shield" },
  positive: { bg: "var(--lm-positive-subtle)", fg: "var(--lm-positive-default)", icon: "check" },
  warning: { bg: "var(--lm-warning-subtle)", fg: "var(--lm-warning-default)", icon: "warning" },
  danger: { bg: "var(--lm-danger-subtle)", fg: "var(--lm-danger-default)", icon: "warning" },
  neutral: { bg: "var(--lm-surface-secondary)", fg: "var(--lm-text-secondary)", icon: "document" },
};

export interface NoticeProps extends React.HTMLAttributes<HTMLDivElement> {
  tone?: NoticeTone;
  title?: string;
  /** Optional action affordance (link/button) rendered after the copy. */
  action?: React.ReactNode;
  icon?: IconName;
}

/** Notice — Figma `molecule.notice` v2.0.1: inline tone banner, icon +
 * Strong/Small copy + optional action; role=status for assistive tech. */
export function Notice({
  tone = "info",
  title,
  action,
  icon,
  className,
  style,
  children,
  ...props
}: NoticeProps) {
  const v = noticeVars[tone];
  return (
    <div
      role="status"
      className={cn("fu-reset", className)}
      style={{
        display: "flex",
        alignItems: "flex-start",
        gap: 10,
        padding: "12px 14px",
        borderRadius: "var(--lm-radius-card)",
        background: v.bg,
        ...style,
      }}
      {...props}
    >
      <Icon name={icon ?? v.icon} size={16} style={{ color: v.fg, marginTop: 2, flex: "none" }} />
      <div className="fu-reset" style={{ flex: 1, minWidth: 0 }}>
        {title ? (
          <Text as="div" variant="label" style={{ color: v.fg, marginBottom: 2 }}>
            {title}
          </Text>
        ) : null}
        <Text as="div" variant="small" style={{ color: v.fg }}>
          {children}
        </Text>
      </div>
      {action}
    </div>
  );
}

export interface KvProps extends React.HTMLAttributes<HTMLDivElement> {
  /** Label column — Small/tertiary. */
  label: string;
  /** Value column — Strong/primary by default; pass ReactNode for custom. */
  value: React.ReactNode;
  /** Stack vertically (narrow detail columns) instead of side-by-side. */
  stacked?: boolean;
}

/** Kv — Figma `molecule.kv` v2.0.1: label/value pair row used in detail and
 * evidence panels; value renders Strong tabular-capable text. */
export function Kv({ label, value, stacked = false, className, style, ...props }: KvProps) {
  return (
    <div
      className={cn("fu-reset", className)}
      style={{
        display: "flex",
        flexDirection: stacked ? "column" : "row",
        alignItems: stacked ? "flex-start" : "baseline",
        justifyContent: "space-between",
        gap: stacked ? 2 : 16,
        padding: stacked ? "8px 0" : "6px 0",
        ...style,
      }}
      {...props}
    >
      <Text variant="small" color="tertiary" style={{ flex: stacked ? undefined : "0 0 40%" }}>
        {label}
      </Text>
      {typeof value === "string" ? (
        <Text variant="strong" color="primary" style={{ textAlign: stacked ? "left" : "right" }}>
          {value}
        </Text>
      ) : (
        value
      )}
    </div>
  );
}

export type StepState = "done" | "current" | "todo";

export interface StepProps extends React.HTMLAttributes<HTMLDivElement> {
  /** 1-based step number (rendered when state ≠ done). */
  index: number;
  title: string;
  meta?: string;
  state: StepState;
}

/** Step — Figma `molecule.step` v2.0.1: ordered progress row (onboarding,
 * close flows). Done = positive check; current = accent ring. */
export function Step({ index, title, meta, state, className, style, ...props }: StepProps) {
  const ring =
    state === "done"
      ? { bg: "var(--lm-positive-subtle)", fg: "var(--lm-positive-default)" }
      : state === "current"
        ? { bg: "var(--lm-accent-subtle)", fg: "var(--lm-accent-strong)" }
        : { bg: "var(--lm-surface-secondary)", fg: "var(--lm-text-tertiary)" };
  return (
    <div
      className={cn("fu-reset", className)}
      aria-current={state === "current" ? "step" : undefined}
      style={{ display: "flex", alignItems: "center", gap: 12, minHeight: 48, ...style }}
      {...props}
    >
      <span
        className="fu-reset"
        style={{
          display: "inline-flex",
          alignItems: "center",
          justifyContent: "center",
          width: 32,
          height: 32,
          borderRadius: 999,
          background: ring.bg,
          color: ring.fg,
          fontSize: 12,
          lineHeight: "18px",
          fontWeight: 600,
          flex: "none",
        }}
      >
        {state === "done" ? <Icon name="check" size={14} /> : index}
      </span>
      <div className="fu-reset" style={{ flex: 1, minWidth: 0 }}>
        <Text variant="strong" color={state === "todo" ? "tertiary" : "primary"} truncate>
          {title}
        </Text>
        {meta ? (
          <Text variant="small" color="tertiary" truncate>
            {meta}
          </Text>
        ) : null}
      </div>
    </div>
  );
}

export interface ChoiceProps
  extends Omit<React.ButtonHTMLAttributes<HTMLButtonElement>, "children"> {
  icon?: IconName;
  title: string;
  /** Secondary line. */
  subtitle?: string;
  selected?: boolean;
}

/** Choice — Figma `molecule.choice` v2.0.1: selectable option card
 * (pickers, onboarding decisions). Selected = accent border + accent-subtle. */
export const Choice = React.forwardRef<HTMLButtonElement, ChoiceProps>(
  (
    { icon, title, subtitle, selected = false, className, style, type = "button", ...props },
    ref,
  ) => {
    return (
      <button
        ref={ref}
        type={type}
        aria-pressed={selected}
        className={cn("fu-reset fu-focusable", className)}
        style={{
          display: "flex",
          alignItems: "center",
          gap: 12,
          width: "100%",
          minHeight: 64,
          padding: "12px 16px",
          borderRadius: "var(--lm-radius-card)",
          border: selected
            ? "1px solid var(--lm-accent-strong)"
            : "1px solid var(--lm-border-default)",
          background: selected ? "var(--lm-accent-subtle)" : "var(--lm-surface-primary)",
          cursor: "pointer",
          textAlign: "left",
          fontFamily: "inherit",
          ...style,
        }}
        {...props}
      >
        {icon ? (
          <span
            className="fu-reset"
            style={{
              display: "inline-flex",
              alignItems: "center",
              justifyContent: "center",
              width: 40,
              height: 40,
              borderRadius: 12,
              background: selected ? "var(--lm-surface-primary)" : "var(--lm-surface-secondary)",
              color: selected ? "var(--lm-accent-strong)" : "var(--lm-text-secondary)",
              flex: "none",
            }}
          >
            <Icon name={icon} size={18} />
          </span>
        ) : null}
        <span className="fu-reset" style={{ flex: 1, minWidth: 0 }}>
          <Text variant="strong" color="primary" truncate>
            {title}
          </Text>
          {subtitle ? (
            <Text variant="small" color="secondary" truncate>
              {subtitle}
            </Text>
          ) : null}
        </span>
        <span
          className="fu-reset"
          aria-hidden
          style={{
            width: 20,
            height: 20,
            borderRadius: 999,
            border: selected
              ? "6px solid var(--lm-accent-strong)"
              : "2px solid var(--lm-border-strong)",
            flex: "none",
          }}
        />
      </button>
    );
  },
);
Choice.displayName = "Choice";
