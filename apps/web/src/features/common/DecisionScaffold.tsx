//! `organism.action-review` (design-map 7:496) — the shared decision layout
//! for UX v2.0.1: title/body/amount + status chip + kv/evidence rows +
//! notice + a sticky primary action. Used by the dependent-actions lane
//! (payments prepare/approve/release, bank-match, ask-proposal) — there is
//! no ReviewPageTemplate/DecisionBar component in `@finops/ui`, so the
//! design-map organism is composed from existing primitives here.

import { Badge, Button, MoneyText, Notice, Text } from "@finops/ui";

import { Card } from "./States";

export interface DecisionAction {
  label: string;
  onPress: () => void;
  /** Danger only for genuinely destructive decisions (e.g. reject). */
  variant?: "primary" | "secondary" | "danger" | "ghost";
  disabled?: boolean;
  loading?: boolean;
}

/** One labelled fact row — label above value, matching the kv evidence
 * treatment in the design map. */
export function DecisionKv({ label, value }: { label: string; value: React.ReactNode }) {
  return (
    <div style={{ minWidth: 120 }}>
      <Text variant="caption" color="tertiary" style={{ display: "block" }}>
        {label}
      </Text>
      <div style={{ marginTop: 2 }}>
        {typeof value === "string" ? (
          <Text variant="strong" color="primary">
            {value}
          </Text>
        ) : (
          value
        )}
      </div>
    </div>
  );
}

/** Decision surface: a single card carrying the facts being decided, any
 * notice (blocker/error verbatim), and the action row — the last action is
 * the primary. `amount`/`currency` render tabular via MoneyText. */
export function DecisionScaffold({
  title,
  body,
  amount,
  currency,
  status,
  statusTone,
  notice,
  children,
  actions,
}: {
  title: string;
  /** Supporting copy under the title (who/what this affects). */
  body?: string;
  /** Monetary_String — never a number. */
  amount?: string | null;
  currency?: string | null;
  /** Status chip text (e.g. "Awaiting approval"). */
  status?: string;
  statusTone?: "neutral" | "accent" | "success" | "warning" | "danger" | "info";
  /** Verbatim notice — server error, policy warning, designed blocker. */
  notice?: {
    tone?: "info" | "positive" | "warning" | "danger" | "neutral";
    title?: string;
    body?: React.ReactNode;
  } | null;
  children?: React.ReactNode;
  actions: DecisionAction[];
}) {
  const primaryIndex = actions.length - 1;
  return (
    <Card role="group" aria-label={title}>
      <div
        style={{
          display: "flex",
          alignItems: "flex-start",
          justifyContent: "space-between",
          gap: 12,
        }}
      >
        <div style={{ minWidth: 0 }}>
          <Text variant="heading" color="primary">
            {title}
          </Text>
          {body ? (
            <Text variant="body" color="secondary" style={{ display: "block", marginTop: 4 }}>
              {body}
            </Text>
          ) : null}
        </div>
        {status ? (
          <Badge tone={statusTone ?? "accent"} style={{ flex: "none" }}>
            {status}
          </Badge>
        ) : null}
      </div>

      {amount ? (
        <div style={{ marginTop: 14 }}>
          <MoneyText
            amount={amount}
            currency={currency ?? undefined}
            variant="money"
            color="primary"
          />
        </div>
      ) : null}

      {children}

      {notice ? (
        <Notice tone={notice.tone ?? "info"} title={notice.title} style={{ marginTop: 14 }}>
          {notice.body}
        </Notice>
      ) : null}

      {actions.length ? (
        <div
          style={{
            display: "flex",
            gap: 8,
            marginTop: 18,
            flexWrap: "wrap",
            justifyContent: "flex-end",
            position: "sticky",
            bottom: 0,
          }}
        >
          {actions.map((a, i) => (
            <Button
              key={a.label}
              variant={a.variant ?? (i === primaryIndex ? "primary" : "secondary")}
              size="md"
              onClick={a.onPress}
              disabled={a.disabled}
              loading={a.loading}
            >
              {a.label}
            </Button>
          ))}
        </div>
      ) : null}
    </Card>
  );
}
