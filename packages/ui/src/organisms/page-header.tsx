import * as React from "react";

import { cn } from "../lib/utils";
import { Text } from "../components/surface";

export interface PageHeaderProps extends React.HTMLAttributes<HTMLDivElement> {
  title: string;
  subtitle?: string;
  /** Right-side actions (e.g. Export secondary + New entry primary). */
  actions?: React.ReactNode;
}

/** PageHeader — Figma organism: 78h row, space-between, pad [12,8];
 * title 24/32 + subtitle 12/18 secondary. */
export function PageHeader({
  title,
  subtitle,
  actions,
  className,
  style,
  ...props
}: PageHeaderProps) {
  return (
    <div
      className={cn("fu-reset fu-pageheader", className)}
      style={{
        display: "flex",
        alignItems: "center",
        justifyContent: "space-between",
        gap: 16,
        minHeight: 78,
        padding: "12px 8px",
        ...style,
      }}
      {...props}
    >
      <div className="fu-reset fu-pageheader-copy" style={{ minWidth: 0 }}>
        <Text as="h1" variant="title" color="primary" truncate>
          {title}
        </Text>
        {subtitle ? (
          <Text variant="small" color="secondary" truncate style={{ marginTop: 4 }}>
            {subtitle}
          </Text>
        ) : null}
      </div>
      {actions ? (
        <div
          className="fu-reset fu-pageheader-actions"
          style={{ display: "flex", alignItems: "center", gap: 10, flex: "none" }}
        >
          {actions}
        </div>
      ) : null}
    </div>
  );
}
