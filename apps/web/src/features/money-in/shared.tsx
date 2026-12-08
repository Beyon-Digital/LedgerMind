//! Shared building blocks for the money-in lane (web) — error surfaces,
//! the sticky decision bar, verbatim money display, party-name resolution.

import { Badge, Button, MoneyText, Surface, Text } from "@finops/ui";
import type { IconName } from "@finops/icons";
import { IconChip, SectionTitle, Skeleton } from "@finops/ui/primitives";

import type { CommercialContact } from "./api";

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
  return <MoneyText amount={amount} currency={currency ?? null} variant={variant} />;
}

/** Layout-matched loading state: a heading row and a few content blocks. */
export function LaneLoading({ label = "Loading" }: { label?: string }): React.JSX.Element {
  return (
    <div role="status" aria-label={label} className="flex flex-col gap-4 py-4">
      <Skeleton className="h-6 w-48" />
      <Skeleton className="h-24 w-full" />
      <Skeleton className="h-24 w-full" />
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

/** Two letters for a person or company, or nothing when there is no name. */
export function initialsOf(name: string | null | undefined): string | undefined {
  const words = (name ?? "").split(/\s+/).filter((word) => /^[\p{L}\p{N}]/u.test(word));
  const [first, second] = words;
  if (!first) return undefined;
  return (second ? `${first.charAt(0)}${second.charAt(0)}` : first.slice(0, 2)).toUpperCase();
}

/** A titled card: a section of a record, found by its picture. */
export function SectionCard({
  icon,
  title,
  subtitle,
  children,
}: {
  icon: IconName;
  title: string;
  subtitle?: string;
  children: React.ReactNode;
}): React.JSX.Element {
  return (
    <Surface bordered radius="xl" elevation="md" style={{ padding: 16, minWidth: 0 }}>
      <SectionTitle icon={icon} className="mb-3">
        {title}
      </SectionTitle>
      {subtitle ? (
        <Text as="p" variant="small" color="tertiary" style={{ margin: "0 0 12px" }}>
          {subtitle}
        </Text>
      ) : null}
      {children}
    </Surface>
  );
}

/** A summary figure with its picture beside the label. */
export function FigureCard({
  icon,
  label,
  value,
  currency,
  loading = false,
  accent = false,
}: {
  icon: IconName;
  label: string;
  /** Monetary_String with its `currency`; without one, text shown as is. */
  value: string;
  currency?: string | null;
  loading?: boolean;
  accent?: boolean;
}): React.JSX.Element {
  return (
    <Surface
      tone={accent ? "selected" : "primary"}
      radius="xl"
      bordered
      elevation="md"
      style={{ padding: 16, minWidth: 0 }}
    >
      <div className="flex items-center gap-2">
        <IconChip icon={icon} size="sm" />
        <Text variant="small" color="secondary" truncate>
          {label}
        </Text>
      </div>
      <div style={{ marginTop: 10 }}>
        {loading ? (
          <Skeleton className="h-8 w-32" />
        ) : (
          <MoneyText
            amount={value}
            currency={currency}
            variant="title"
            color={accent ? "accent" : "primary"}
          />
        )}
      </div>
    </Surface>
  );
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
