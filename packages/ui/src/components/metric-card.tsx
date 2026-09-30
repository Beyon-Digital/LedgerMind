import * as React from "react";

import { cn } from "../lib/utils";
import { Badge, type BadgeTone } from "./badge";
import { Icon } from "./icon";
import { Skeleton } from "./feedback";
import { Surface } from "./surface";
import { Text, MoneyText } from "./surface";
import type { IconName } from "@finops/icons";

export interface MetricCardProps extends React.HTMLAttributes<HTMLDivElement> {
  label: string;
  /** Monetary_String — stays a string end to end. */
  value: string;
  currency?: string;
  /** Delta chip, e.g. "+12.4%". */
  delta?: string;
  deltaTone?: BadgeTone;
  /** Footer line, e.g. "vs last month" or "₹ 1.2L due soon". */
  footer?: string;
  footerIcon?: IconName;
  /** Accent tone = the highlighted card in the Figma KPI row. */
  tone?: "default" | "accent";
  loading?: boolean;
}

/** MetricCard — Figma molecule: pad18 r18 border + shadow-md; label 12/18
 * secondary + tone badge; value 24/32 SemiBold (accent/strong on accent
 * tone); footer 12/18 secondary with trend icon. */
export function MetricCard({
  label,
  value,
  currency,
  delta,
  deltaTone = "success",
  footer,
  footerIcon = "arrow-up-right",
  tone = "default",
  loading = false,
  className,
  style,
  ...props
}: MetricCardProps) {
  const accent = tone === "accent";
  return (
    <Surface
      tone={accent ? "selected" : "primary"}
      radius="2xl"
      bordered
      elevation="md"
      className={className}
      style={{ padding: 18, minWidth: 0, ...style }}
      {...props}
    >
      <div
        className="fu-reset"
        style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8 }}
      >
        <Text variant="small" color="secondary" truncate>
          {label}
        </Text>
        {delta ? <Badge tone={deltaTone}>{delta}</Badge> : null}
      </div>
      <div className="fu-reset" style={{ marginTop: 10 }}>
        {loading ? (
          <Skeleton height={32} width="60%" radius={10} />
        ) : (
          <MoneyText
            amount={value}
            currency={currency}
            variant="title"
            color={accent ? "accent" : "primary"}
          />
        )}
      </div>
      <div
        className="fu-reset"
        style={{
          display: "flex",
          alignItems: "center",
          gap: 6,
          marginTop: 10,
          color: "var(--lm-text-secondary)",
        }}
      >
        {loading ? (
          <Skeleton height={14} width="45%" />
        ) : footer ? (
          <>
            <Icon name={footerIcon} size={14} />
            <Text variant="small" color="secondary" truncate>
              {footer}
            </Text>
          </>
        ) : null}
      </div>
    </Surface>
  );
}

/** KPIGrid — the 4-column metric row; collapses to 2 then 1 on narrow. */
export function KPIGrid({ children, style, ...props }: React.HTMLAttributes<HTMLDivElement>) {
  return (
    <div
      className="fu-reset fu-kpi-grid"
      style={{
        display: "grid",
        gap: 16,
        gridTemplateColumns: "repeat(auto-fit, minmax(230px, 1fr))",
        ...style,
      }}
      {...props}
    >
      {children}
    </div>
  );
}
