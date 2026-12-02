import * as React from "react";

import { cn } from "../lib/utils";
import { Badge } from "../components/badge";
import { Button } from "../components/button";
import { Checkbox } from "../components/checkbox";
import { Divider } from "../components/feedback";
import { SegmentedControl, TabItem } from "../components/tabs";
import { Surface, Text, MoneyText } from "../components/surface";

export interface WorkbenchTransaction {
  id: string;
  date: string;
  entity: string;
  detail?: string;
  amount: string;
  currency?: string;
  selected?: boolean;
}

export interface WorkbenchSuggestion {
  id: string;
  /** Confidence percent label, e.g. "96%". */
  confidence: string;
  entity: string;
  detail?: string;
  amount: string;
  currency?: string;
}

export interface ReconciliationWorkbenchProps
  extends Omit<React.HTMLAttributes<HTMLDivElement>, "onToggle"> {
  /** e.g. "12 transactions need review". */
  summary: string;
  tab: string;
  tabs: string[];
  onTabChange: (tab: string) => void;
  transactions: WorkbenchTransaction[];
  onToggle?: (id: string, checked: boolean) => void;
  suggestions: WorkbenchSuggestion[];
  onMatch?: (suggestionId: string) => void;
  onReject?: (suggestionId: string) => void;
  /** Right-rail content below suggestions (rules, notes). */
  railFooter?: React.ReactNode;
}

/** ReconciliationWorkbench — Figma organism: r20 border shadow-lg;
 * header "Reconcile bank feed" + summary + SegmentedControl; divider;
 * left "Bank transactions" pane + right MatchSuggestion rail. */
export function ReconciliationWorkbench({
  summary,
  tab,
  tabs,
  onTabChange,
  transactions,
  onToggle,
  suggestions,
  onMatch,
  onReject,
  railFooter,
  className,
  style,
  ...props
}: ReconciliationWorkbenchProps) {
  return (
    <Surface
      tone="primary"
      radius="xl"
      bordered
      elevation="lg"
      className={className}
      style={{ overflow: "hidden", ...style }}
      {...props}
    >
      <div
        className="fu-reset"
        style={{
          display: "flex",
          alignItems: "center",
          justifyContent: "space-between",
          gap: 16,
          padding: "14px 16px",
          flexWrap: "wrap",
        }}
      >
        <div>
          <Text as="h2" variant="headingSm" color="primary">
            Reconcile bank feed
          </Text>
          <Text variant="caption" color="tertiary" style={{ marginTop: 2 }}>
            {summary}
          </Text>
        </div>
        <SegmentedControl>
          {tabs.map((t) => (
            <TabItem key={t} role="tab" selected={t === tab} onClick={() => onTabChange(t)}>
              {t}
            </TabItem>
          ))}
        </SegmentedControl>
      </div>
      <Divider />
      <div
        className="fu-reset"
        style={{ display: "flex", alignItems: "stretch", flexWrap: "wrap" }}
      >
        <div
          className="fu-scroll"
          style={{ flex: "1 1 560px", minWidth: 0, maxHeight: 460, overflowY: "auto" }}
        >
          <Text
            variant="smallMedium"
            color="secondary"
            style={{ display: "block", padding: "10px 16px 4px" }}
          >
            Bank transactions
          </Text>
          {transactions.map((tx) => (
            <div
              key={tx.id}
              role={onToggle ? "button" : undefined}
              tabIndex={onToggle ? 0 : undefined}
              onClick={onToggle ? () => onToggle(tx.id, !(tx.selected ?? false)) : undefined}
              onKeyDown={
                onToggle
                  ? (e) => {
                      if (e.key === "Enter" || e.key === " ") {
                        e.preventDefault();
                        onToggle(tx.id, !(tx.selected ?? false));
                      }
                    }
                  : undefined
              }
              className={cn(
                "fu-reset fu-row",
                onToggle && "fu-row--clickable",
                tx.selected && "fu-row--selected",
              )}
              style={{
                display: "flex",
                alignItems: "center",
                gap: 10,
                minHeight: 56,
                padding: "0 16px",
              }}
            >
              {onToggle ? (
                <span
                  onClick={(e) => e.stopPropagation()}
                  style={{ display: "inline-flex", flex: "none" }}
                >
                  <Checkbox
                    checked={tx.selected ?? false}
                    onChange={(e) => onToggle(tx.id, e.currentTarget.checked)}
                    aria-label={`Select ${tx.entity}`}
                  />
                </span>
              ) : null}
              <Text variant="small" color="secondary" style={{ width: 70, flex: "none" }}>
                {tx.date}
              </Text>
              <div style={{ flex: 1, minWidth: 0 }}>
                <Text variant="smallMedium" color="primary" truncate>
                  {tx.entity}
                </Text>
                {tx.detail ? (
                  <Text variant="small" color="tertiary" truncate>
                    {tx.detail}
                  </Text>
                ) : null}
              </div>
              <MoneyText
                amount={tx.amount}
                currency={tx.currency}
                variant="smallMedium"
                style={{ width: 120, flex: "none", textAlign: "right" }}
              />
            </div>
          ))}
        </div>
        <div
          className="fu-scroll"
          style={{
            flex: "1 1 320px",
            minWidth: 280,
            borderLeft: "1px solid var(--lm-border-default)",
            padding: 16,
            display: "flex",
            flexDirection: "column",
            gap: 12,
            maxHeight: 460,
            overflowY: "auto",
          }}
        >
          {suggestions.map((s) => (
            <Surface
              key={s.id}
              tone="primary"
              radius="lg"
              bordered
              elevation="lg"
              style={{ padding: 14 }}
            >
              <div
                style={{
                  display: "flex",
                  alignItems: "center",
                  justifyContent: "space-between",
                  marginBottom: 8,
                }}
              >
                <Text variant="caption" color="tertiary">
                  Suggested match
                </Text>
                <Badge tone="success">{s.confidence}</Badge>
              </div>
              <Text variant="smallMedium" color="primary" truncate>
                {s.entity}
              </Text>
              {s.detail ? (
                <Text variant="small" color="tertiary" truncate>
                  {s.detail}
                </Text>
              ) : null}
              <MoneyText
                amount={s.amount}
                currency={s.currency}
                variant="small"
                color="secondary"
                style={{ display: "block", marginTop: 6 }}
              />
              <div style={{ display: "flex", gap: 8, marginTop: 12 }}>
                <Button size="sm" onClick={() => onMatch?.(s.id)}>
                  Match
                </Button>
                <Button size="sm" variant="ghost" onClick={() => onReject?.(s.id)}>
                  Not this
                </Button>
              </div>
            </Surface>
          ))}
          {railFooter}
        </div>
      </div>
    </Surface>
  );
}
