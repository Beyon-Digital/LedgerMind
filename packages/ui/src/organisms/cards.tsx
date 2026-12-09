import * as React from "react";
import { cn } from "../lib/utils";

import { Select } from "../components/input";
import { ActivityItem } from "../components/rows";
import { Surface } from "../components/surface";
import { Text } from "../components/surface";
import { IconChip } from "../primitives/icon-visuals";
import type { IconName } from "@finops/icons";

export interface CardShellProps extends React.HTMLAttributes<HTMLDivElement> {
  title: string;
  /** A picture of what the card holds, drawn before its title. */
  icon?: IconName;
  subtitle?: string;
  /** Right side of the card header (link, select, FilterBar…). */
  aside?: React.ReactNode;
  children: React.ReactNode;
}

/** CardShell — the organism card frame: surface/primary, r20, border,
 * shadow-md, pad x8 y12 with a 15/22 title header. */
export function CardShell({
  title,
  icon,
  subtitle,
  aside,
  className,
  style,
  children,
  ...props
}: CardShellProps) {
  return (
    <Surface
      tone="primary"
      radius="xl"
      bordered
      elevation="md"
      className={cn("fu-card-shell", className)}
      style={{ padding: "8px 16px 12px", ...style }}
      {...props}
    >
      <div
        className="fu-reset fu-card-header"
        style={{
          display: "flex",
          alignItems: "flex-start",
          justifyContent: "space-between",
          gap: 12,
          padding: "10px 12px 8px",
        }}
      >
        {icon ? <IconChip icon={icon} size="sm" /> : null}
        <div className="fu-card-heading" style={{ minWidth: 0, flex: 1 }}>
          <Text as="h2" variant="headingSm" color="primary">
            {title}
          </Text>
          {subtitle ? (
            <Text variant="small" color="tertiary" style={{ marginTop: 2 }}>
              {subtitle}
            </Text>
          ) : null}
        </div>
        {aside ? (
          <div className="fu-card-aside" style={{ flex: "none" }}>
            {aside}
          </div>
        ) : null}
      </div>
      {children}
    </Surface>
  );
}

export interface CashFlowCardProps extends Omit<CardShellProps, "children" | "aside"> {
  /** Paired bars — [in, out] Monetary_Strings per bucket. */
  series: Array<[string, string]>;
  period?: string;
  periods?: string[];
  onPeriodChange?: (period: string) => void;
  height?: number;
  /** Rendered in place of the chart when the series is all zero. */
  empty?: React.ReactNode;
}

/** Pixel-height ratio from exact scale-4 integers — Monetary_Strings never
 * touch a float; only the bigint quotient becomes a rounded px number. */
function scaled4(value: string): bigint {
  const trimmed = (value ?? "").trim();
  if (!/^-?\d+(\.\d+)?$/.test(trimmed)) return 0n;
  const negative = trimmed.startsWith("-");
  const [whole = "0", frac = ""] = trimmed.replace("-", "").split(".");
  const scaled = BigInt(whole) * 10000n + BigInt((frac + "0000").slice(0, 4));
  return negative ? -scaled : scaled;
}

/** CashFlowCard — Figma organism: title + "Money in vs money out" +
 * period Select + paired bar chart (accent bars vs border/strong). */
export function CashFlowCard({
  series,
  period,
  periods = ["30 days", "90 days", "This year"],
  onPeriodChange,
  height = 190,
  empty,
  ...props
}: CashFlowCardProps) {
  const maxScaled = series
    .flatMap(([a, b]) => [scaled4(a), scaled4(b)])
    .reduce((m, v) => (v > m ? v : m), 1n);
  return (
    <CardShell
      {...props}
      title="Cash flow"
      subtitle="Money in vs money out"
      aside={
        onPeriodChange ? (
          <Select
            value={period}
            onChange={(e) => onPeriodChange(e.currentTarget.value)}
            aria-label="Period"
            size="sm"
          >
            {periods.map((p) => (
              <option key={p} value={p}>
                {p}
              </option>
            ))}
          </Select>
        ) : undefined
      }
    >
      {empty ?? (
        <div
          className="fu-reset"
          role="img"
          aria-label="Cash flow bar chart"
          style={{
            display: "flex",
            alignItems: "flex-end",
            gap: 10,
            height,
            padding: "8px 14px 4px",
          }}
        >
          {series.map(([inn, out], i) => {
            const hIn = Math.max(6, Number((scaled4(inn) * BigInt(height - 40)) / maxScaled));
            const hOut = Math.max(6, Number((scaled4(out) * BigInt(height - 40)) / maxScaled));
            return (
              <div
                key={i}
                style={{
                  display: "flex",
                  alignItems: "flex-end",
                  gap: 4,
                  flex: 1,
                  minWidth: 0,
                  height: "100%",
                }}
              >
                <div
                  className="fu-bar"
                  style={{
                    flex: 1,
                    height: hIn,
                    borderRadius: 5,
                    background: "var(--lm-accent-default)",
                  }}
                />
                <div
                  className="fu-bar"
                  style={{
                    flex: 1,
                    height: hOut,
                    borderRadius: 5,
                    background: "var(--lm-border-strong)",
                  }}
                />
              </div>
            );
          })}
        </div>
      )}
    </CardShell>
  );
}

export interface RecentActivityItem {
  id: string;
  title: string;
  meta: string;
  icon?: IconName;
}

export interface RecentActivityCardProps
  extends Omit<CardShellProps, "children" | "aside" | "subtitle"> {
  items: RecentActivityItem[];
  onViewAll?: () => void;
}

/** RecentActivityCard — Figma organism: title + "View all" link +
 * ActivityItem list. */
export function RecentActivityCard({ items, onViewAll, ...props }: RecentActivityCardProps) {
  return (
    <CardShell
      {...props}
      title="Recent activity"
      aside={
        onViewAll ? (
          <button type="button" className="fu-link" onClick={onViewAll}>
            View all
          </button>
        ) : undefined
      }
    >
      <div className="fu-reset">
        {items.length === 0 ? (
          <Text
            variant="small"
            color="tertiary"
            style={{ display: "block", padding: "8px 12px 14px" }}
          >
            Nothing yet.
          </Text>
        ) : (
          items.map((item) => (
            <ActivityItem key={item.id} icon={item.icon} title={item.title} meta={item.meta} />
          ))
        )}
      </div>
    </CardShell>
  );
}
