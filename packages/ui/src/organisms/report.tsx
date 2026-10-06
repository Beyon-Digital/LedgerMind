import * as React from "react";

import { Badge } from "../components/badge";
import { RowSkeleton } from "../components/rows";
import { Surface, Text, MoneyText } from "../components/surface";

export interface ReportRowData {
  accountNumber: string;
  accountName: string;
  /** Per-column Monetary_Strings (e.g. debit/credit/net). */
  amounts: string[];
}

export interface ReportSectionData {
  name: string;
  rows: ReportRowData[];
  total: string[];
}

export interface FinancialReportProps extends React.HTMLAttributes<HTMLDivElement> {
  title: string;
  subtitle?: string;
  columns: string[];
  sections: ReportSectionData[];
  /** Grand totals aligned to columns. */
  totals?: string[];
  balanced?: boolean;
  loading?: boolean;
}

/** FinancialReport — Figma organism: statement table (trial balance /
 * income statement / balance sheet): section headers, right-aligned
 * tabular amounts, section totals, balanced badge. */
export function FinancialReport({
  title,
  subtitle,
  columns,
  sections,
  totals,
  balanced,
  loading = false,
  className,
  style,
  ...props
}: FinancialReportProps) {
  return (
    <Surface
      tone="primary"
      radius="xl"
      bordered
      elevation="md"
      className={className}
      style={{ padding: "12px 8px", ...style }}
      {...props}
    >
      <div
        className="fu-reset"
        style={{
          display: "flex",
          alignItems: "center",
          justifyContent: "space-between",
          padding: "2px 10px 10px",
        }}
      >
        <div>
          <Text as="h2" variant="headingSm" color="primary">
            {title}
          </Text>
          {subtitle ? (
            <Text variant="small" color="tertiary" style={{ marginTop: 2 }}>
              {subtitle}
            </Text>
          ) : null}
        </div>
        {balanced !== undefined ? (
          <Badge tone={balanced ? "success" : "warning"}>
            {balanced ? "Balanced" : "Out of balance"}
          </Badge>
        ) : null}
      </div>
      <div
        className="fu-reset"
        role="row"
        style={{
          display: "grid",
          gridTemplateColumns: `minmax(0,1fr) repeat(${columns.length}, 140px)`,
          gap: 8,
          padding: "8px 16px",
          borderTop: "1px solid var(--lm-border-default)",
          borderBottom: "1px solid var(--lm-border-default)",
        }}
      >
        <Text variant="caption" color="tertiary" style={{ textTransform: "uppercase" }}>
          Account
        </Text>
        {columns.map((c) => (
          <Text
            key={c}
            variant="caption"
            color="tertiary"
            style={{ textAlign: "right", textTransform: "uppercase" }}
          >
            {c}
          </Text>
        ))}
      </div>
      {loading ? (
        <div className="fu-reset" style={{ padding: "4px 8px 8px" }}>
          {Array.from({ length: 5 }).map((_, i) => (
            <RowSkeleton key={i} />
          ))}
        </div>
      ) : null}
      {!loading &&
        sections.map((section) => (
          <div key={section.name}>
            <Text
              variant="smallMedium"
              color="secondary"
              style={{ display: "block", padding: "12px 16px 4px", textTransform: "uppercase" }}
            >
              {section.name}
            </Text>
            {section.rows.map((row, i) => (
              <div
                key={`${row.accountNumber}-${i}`}
                role="row"
                className="fu-reset fu-row"
                style={{
                  display: "grid",
                  gridTemplateColumns: `minmax(0,1fr) repeat(${columns.length}, 140px)`,
                  gap: 8,
                  padding: "8px 16px",
                  alignItems: "center",
                }}
              >
                <div style={{ minWidth: 0 }}>
                  <Text variant="smallMedium" color="primary" truncate>
                    {row.accountName}
                  </Text>
                  <Text variant="caption" color="tertiary" truncate>
                    {row.accountNumber}
                  </Text>
                </div>
                {row.amounts.map((amount, ci) => (
                  <MoneyText
                    key={ci}
                    amount={amount}
                    variant="small"
                    style={{ textAlign: "right", display: "block" }}
                  />
                ))}
              </div>
            ))}
            <div
              className="fu-reset"
              style={{
                display: "grid",
                gridTemplateColumns: `minmax(0,1fr) repeat(${columns.length}, 140px)`,
                gap: 8,
                padding: "8px 16px",
                alignItems: "center",
                background: "var(--lm-surface-secondary)",
              }}
            >
              <Text variant="smallMedium" color="primary">
                Total {section.name}
              </Text>
              {section.total.map((amount, ci) => (
                <MoneyText
                  key={ci}
                  amount={amount}
                  variant="smallMedium"
                  style={{ textAlign: "right", display: "block" }}
                />
              ))}
            </div>
          </div>
        ))}
      {totals ? (
        <div
          className="fu-reset"
          style={{
            display: "grid",
            gridTemplateColumns: `minmax(0,1fr) repeat(${columns.length}, 140px)`,
            gap: 8,
            padding: "10px 16px",
            alignItems: "center",
            borderTop: "1px solid var(--lm-border-strong)",
            marginTop: 4,
          }}
        >
          <Text variant="smallMedium" color="primary">
            Total
          </Text>
          {totals.map((amount, ci) => (
            <MoneyText
              key={ci}
              amount={amount}
              variant="smallMedium"
              color="accent"
              style={{ textAlign: "right", display: "block" }}
            />
          ))}
        </div>
      ) : null}
    </Surface>
  );
}
