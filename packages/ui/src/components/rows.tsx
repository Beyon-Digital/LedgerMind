import * as React from "react";

import { cn } from "../lib/utils";
import { Badge, type BadgeTone } from "./badge";
import { Checkbox } from "./checkbox";
import { Icon } from "./icon";
import { IconButton } from "./button";
import { Skeleton } from "./feedback";
import { Text, MoneyText } from "./surface";
import type { IconName } from "@finops/icons";

interface RowShellProps extends React.HTMLAttributes<HTMLDivElement> {
  selected?: boolean;
  flagged?: boolean;
}

/** Shared row shell — h56, gap10, hover/selected/flagged treatments. */
function RowShell({ selected, flagged, className, style, ...props }: RowShellProps) {
  return (
    <div
      className={cn(
        "fu-reset fu-row",
        "fu-row--clickable",
        selected && "fu-row--selected",
        flagged && "fu-row--flagged",
        className,
      )}
      style={{
        display: "flex",
        alignItems: "center",
        gap: 10,
        minHeight: 56,
        padding: "0 12px",
        ...style,
      }}
      {...props}
    />
  );
}

export interface TransactionRowProps extends Omit<RowShellProps, "children"> {
  date: string;
  /** Primary line — counterparty/payee. */
  title: string;
  /** Secondary line — e.g. "UPI · Ref 29481". */
  subtitle?: string;
  category?: string;
  status?: { label: string; tone: BadgeTone };
  /** Signed Monetary_String ("- 24,890.0000"). */
  amount: string;
  currency?: string;
  checked?: boolean;
  onCheckedChange?: (checked: boolean) => void;
  onMore?: () => void;
}

/** TransactionRow — Figma molecule: checkbox, 70w date, entity title+ref,
 * category, status Badge, 120w amount, overflow menu. */
export function TransactionRow({
  date,
  title,
  subtitle,
  category,
  status,
  amount,
  currency,
  checked,
  onCheckedChange,
  onMore,
  ...props
}: TransactionRowProps) {
  return (
    <RowShell {...props}>
      {onCheckedChange ? (
        <Checkbox
          checked={checked}
          onChange={(e) => onCheckedChange(e.currentTarget.checked)}
          onClick={(e) => e.stopPropagation()}
          aria-label={`Select ${title}`}
        />
      ) : null}
      <Text variant="small" color="secondary" style={{ width: 70, flex: "none" }}>
        {date}
      </Text>
      <div className="fu-reset" style={{ flex: 1, minWidth: 0 }}>
        <Text variant="smallMedium" color="primary" truncate>
          {title}
        </Text>
        {subtitle ? (
          <Text variant="small" color="tertiary" truncate>
            {subtitle}
          </Text>
        ) : null}
      </div>
      {category ? (
        <Text
          variant="small"
          color="secondary"
          truncate
          style={{ width: 150, flex: "none", textAlign: "right" }}
        >
          {category}
        </Text>
      ) : null}
      {status ? (
        <span style={{ width: 76, flex: "none", textAlign: "center" }}>
          <Badge tone={status.tone}>{status.label}</Badge>
        </span>
      ) : null}
      <MoneyText
        amount={amount}
        currency={currency}
        variant="smallMedium"
        style={{ width: 120, flex: "none", textAlign: "right" }}
      />
      {onMore ? (
        <IconButton
          icon="more"
          aria-label={`Actions for ${title}`}
          variant="ghost"
          size="sm"
          onClick={(e) => {
            e.stopPropagation();
            onMore();
          }}
        />
      ) : null}
    </RowShell>
  );
}

export interface RecordRowProps extends Omit<RowShellProps, "children"> {
  /** Leading monogram/avatar text or icon. */
  icon?: IconName;
  initials?: string;
  title: string;
  subtitle?: string;
  /** Right column top line — usually an amount or date. */
  trailingTop?: React.ReactNode;
  trailingBottom?: React.ReactNode;
  status?: { label: string; tone: BadgeTone };
}

/** RecordRow — generic entity row (invoices, bills, contacts, accounts,
 * documents, automations): leading avatar/icon + title/subtitle + status +
 * trailing two-line column. Specialized row props map onto this shape. */
export function RecordRow({
  icon,
  initials,
  title,
  subtitle,
  trailingTop,
  trailingBottom,
  status,
  ...props
}: RecordRowProps) {
  return (
    <RowShell {...props}>
      {initials ? (
        <span
          className="fu-reset"
          style={{
            display: "inline-flex",
            alignItems: "center",
            justifyContent: "center",
            width: 36,
            height: 36,
            borderRadius: 10,
            background: "var(--lm-surface-secondary)",
            color: "var(--lm-text-secondary)",
            fontSize: 11,
            fontWeight: 600,
            flex: "none",
          }}
        >
          {initials}
        </span>
      ) : icon ? (
        <span
          className="fu-reset"
          style={{
            display: "inline-flex",
            alignItems: "center",
            justifyContent: "center",
            width: 36,
            height: 36,
            borderRadius: 10,
            background: "var(--lm-surface-secondary)",
            color: "var(--lm-text-secondary)",
            flex: "none",
          }}
        >
          <Icon name={icon} size={16} />
        </span>
      ) : null}
      <div className="fu-reset" style={{ flex: 1, minWidth: 0 }}>
        <Text variant="smallMedium" color="primary" truncate>
          {title}
        </Text>
        {subtitle ? (
          <Text variant="small" color="tertiary" truncate>
            {subtitle}
          </Text>
        ) : null}
      </div>
      {status ? <Badge tone={status.tone}>{status.label}</Badge> : null}
      {trailingTop || trailingBottom ? (
        <div className="fu-reset" style={{ flex: "none", textAlign: "right", minWidth: 90 }}>
          {trailingTop ? (
            <Text variant="smallMedium" color="primary" truncate>
              {trailingTop}
            </Text>
          ) : null}
          {trailingBottom ? (
            <Text variant="small" color="tertiary" truncate>
              {trailingBottom}
            </Text>
          ) : null}
        </div>
      ) : null}
    </RowShell>
  );
}

export interface ActivityItemProps extends Omit<RowShellProps, "children"> {
  icon?: IconName;
  title: string;
  /** e.g. "3 min ago · Banking" */
  meta: string;
}

/** ActivityItem — Figma molecule: sparkles tile + title + meta line. */
export function ActivityItem({ icon = "sparkles", title, meta, ...props }: ActivityItemProps) {
  return (
    <RowShell {...props} style={{ minHeight: 48, ...props.style }}>
      <span
        className="fu-reset"
        style={{
          display: "inline-flex",
          alignItems: "center",
          justifyContent: "center",
          width: 32,
          height: 32,
          borderRadius: 10,
          background: "var(--lm-accent-subtle)",
          color: "var(--lm-accent-strong)",
          flex: "none",
        }}
      >
        <Icon name={icon} size={14} />
      </span>
      <div className="fu-reset" style={{ flex: 1, minWidth: 0 }}>
        <Text variant="smallMedium" color="primary" truncate>
          {title}
        </Text>
        <Text variant="caption" color="tertiary" truncate>
          {meta}
        </Text>
      </div>
    </RowShell>
  );
}

export interface PromptChipProps extends React.ButtonHTMLAttributes<HTMLButtonElement> {}

/** PromptChip — Figma molecule: h32 pill, sparkles14 + 11/16 secondary
 * suggestion for the Copilot composer. */
export function PromptChip({ className, style, type = "button", children, ...props }: PromptChipProps) {
  return (
    <button
      type={type}
      className={cn("fu-reset fu-focusable", className)}
      style={{
        display: "inline-flex",
        alignItems: "center",
        gap: 6,
        height: 32,
        padding: "0 12px 0 10px",
        borderRadius: 999,
        border: "none",
        background: "var(--lm-surface-secondary)",
        color: "var(--lm-text-secondary)",
        fontSize: 11,
        lineHeight: "16px",
        fontWeight: 500,
        letterSpacing: "0.11px",
        cursor: "pointer",
        whiteSpace: "nowrap",
        ...style,
      }}
      {...props}
    >
      <Icon name="sparkles" size={14} style={{ color: "var(--lm-accent-strong)" }} />
      {children}
    </button>
  );
}

export interface EmptyStateProps extends React.HTMLAttributes<HTMLDivElement> {
  icon?: IconName;
  title: string;
  body?: string;
  action?: React.ReactNode;
}

/** EmptyState — centered icon + title + body + optional CTA. */
export function EmptyState({
  icon = "inbox",
  title,
  body,
  action,
  className,
  style,
  ...props
}: EmptyStateProps) {
  return (
    <div
      className={cn("fu-reset", className)}
      style={{
        display: "flex",
        flexDirection: "column",
        alignItems: "center",
        justifyContent: "center",
        gap: 8,
        padding: "48px 24px",
        textAlign: "center",
        ...style,
      }}
      {...props}
    >
      <span
        className="fu-reset"
        style={{
          display: "inline-flex",
          alignItems: "center",
          justifyContent: "center",
          width: 48,
          height: 48,
          borderRadius: 14,
          background: "var(--lm-surface-secondary)",
          color: "var(--lm-text-tertiary)",
          marginBottom: 4,
        }}
      >
        <Icon name={icon} size={22} />
      </span>
      <Text variant="headingSm" color="primary">
        {title}
      </Text>
      {body ? (
        <Text variant="small" color="secondary" style={{ maxWidth: 340 }}>
          {body}
        </Text>
      ) : null}
      {action ? <div style={{ marginTop: 8 }}>{action}</div> : null}
    </div>
  );
}

export interface ErrorStateProps extends Omit<EmptyStateProps, "icon" | "action"> {
  onRetry?: () => void;
  retryLabel?: string;
}

/** ErrorState — empty state with danger icon + retry affordance. */
export function ErrorState({ title, body, onRetry, retryLabel = "Try again", ...props }: ErrorStateProps) {
  return (
    <EmptyState
      icon="close"
      title={title}
      body={body}
      action={
        onRetry ? (
          <button type="button" className="fu-link" onClick={onRetry}>
            {retryLabel}
          </button>
        ) : undefined
      }
      {...props}
    />
  );
}

/** PermissionState — 403 surface: lock-ish icon + guidance. */
export function PermissionState({ title, body, ...props }: EmptyStateProps) {
  return <EmptyState icon="settings" title={title} body={body} {...props} />;
}

export function RowSkeleton(): React.JSX.Element {
  return (
    <div
      className="fu-reset"
      style={{ display: "flex", alignItems: "center", gap: 10, minHeight: 56, padding: "0 12px" }}
    >
      <Skeleton width={36} height={36} radius={10} />
      <div style={{ flex: 1 }}>
        <Skeleton height={13} width="55%" style={{ marginBottom: 6 }} />
        <Skeleton height={11} width="35%" />
      </div>
      <Skeleton height={13} width={90} />
    </div>
  );
}
