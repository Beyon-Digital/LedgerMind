//! Shared building blocks for the money-in lane (web) — error surfaces,
//! the sticky decision bar, verbatim money display, party-name resolution.

import { Badge, Button, MoneyText, Spinner, Surface, Text } from "@finops/ui";

import type { CommercialContact } from "./api";
import { currencySymbol } from "./model";

/** Sticky bottom action bar — the decision-layout primary affordance
 * (design map: sticky primary action on phone; kept on desktop). */
export function DecisionBar({
  note,
  children,
}: {
  note?: string;
  children: React.ReactNode;
}): React.JSX.Element {
  return (
    <div className="lm-decision-bar">
      {note ? <span className="lm-decision-bar-note">{note}</span> : null}
      {children}
    </div>
  );
}

/** Inline error/notice surface — the lane's typed "validation"/"conflict"/
 * "unavailable" states render through this. */
export function LaneNotice({
  tone = "danger",
  children,
}: {
  tone?: "danger" | "warning" | "accent" | "neutral";
  children: React.ReactNode;
}): React.JSX.Element {
  const color =
    tone === "danger"
      ? "var(--lm-danger-default)"
      : tone === "warning"
        ? "var(--lm-warning-default)"
        : tone === "accent"
          ? "var(--lm-accent-strong)"
          : "var(--lm-text-secondary)";
  return (
    <Surface tone="secondary" radius="md" style={{ padding: "10px 12px" }} role="alert">
      <Text variant="small" style={{ color }}>
        {children}
      </Text>
    </Surface>
  );
}

/** Monetary_String + currency → display (4dp strings verbatim from the
 * wire; currency rendered as its symbol/code prefix). */
export function Money({
  amount,
  currency,
  variant = "bodyMedium",
}: {
  amount: string | null | undefined;
  currency?: string | null;
  variant?: "bodyMedium" | "title" | "small" | "heading" | "display" | "body";
}): React.JSX.Element {
  if (!amount)
    return (
      <Text variant="body" color="tertiary">
        —
      </Text>
    );
  return <MoneyText amount={amount} currency={currencySymbol(currency)} variant={variant} />;
}

/** Centered loading state. */
export function LaneLoading({ label = "Loading…" }: { label?: string }): React.JSX.Element {
  return (
    <div
      style={{
        display: "flex",
        alignItems: "center",
        gap: 10,
        padding: "32px 0",
        justifyContent: "center",
      }}
    >
      <Spinner size={18} />
      <Text variant="small" color="tertiary">
        {label}
      </Text>
    </div>
  );
}

/** party_id → display name via the contacts list (v2 parties surface there
 * with their role); falls back to a short id so a name-less party still
 * renders honestly. */
export function partyName(
  contacts: CommercialContact[] | undefined,
  partyId: string | null | undefined,
): string {
  if (!partyId) return "—";
  const found = contacts?.find((c) => c.party_id === partyId || c.id === partyId);
  return found?.name ?? `Party ${partyId.slice(0, 8)}`;
}

/** Compact status pill (document status / open-item lifecycle). */
export function StatusPill({
  label,
  tone,
}: {
  label: string;
  tone: "accent" | "neutral" | "success" | "warning" | "danger" | "info";
}): React.JSX.Element {
  return <Badge tone={tone}>{label}</Badge>;
}

/** Post-command recovery affordance — shown when a command failed with a
 * retry hint (nothing was recorded; safe to try again). */
export function RecoveryBar({
  message,
  onRetry,
  retrying,
}: {
  message: string;
  onRetry: () => void;
  retrying?: boolean;
}): React.JSX.Element {
  return (
    <LaneNotice tone="danger">
      {message}{" "}
      <Button variant="ghost" size="sm" onClick={onRetry} loading={retrying}>
        Try again
      </Button>
    </LaneNotice>
  );
}
