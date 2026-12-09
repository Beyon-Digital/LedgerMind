import { ApiError } from "@finops/api-client";
import type { IconName } from "@finops/icons";
import { Button, EmptyState as SharedEmptyState, Surface, Text } from "@finops/ui";
import { IconChip } from "@finops/ui/primitives";

/** Shared padded panel — the surface card used across v2 screens
 * (radius-20, 1px border, 20px padding). */
export function Card({
  children,
  style,
  ...props
}: React.HTMLAttributes<HTMLDivElement>): React.JSX.Element {
  return (
    <Surface bordered radius="2xl" style={{ padding: 20, ...style }} {...props}>
      {children}
    </Surface>
  );
}

/** Shared typed states — the handoff's "recovery" contract: validation,
 * conflict, forbidden, unavailable, offline and unknown are distinct
 * renderables, never a generic red box. */

export type RecoveryKind =
  | "forbidden"
  | "unavailable"
  | "offline"
  | "validation"
  | "conflict"
  | "unknown";

export function recoveryKind(error: unknown): RecoveryKind | null {
  if (error instanceof ApiError) {
    switch (error.kind) {
      case "forbidden":
      case "unauthenticated":
        return "forbidden";
      case "conflict":
        return "conflict";
      case "validation":
        return "validation";
      case "server":
      case "throttled":
        return "unavailable";
      case "network":
        return "offline";
      default:
        return null;
    }
  }
  if (error instanceof TypeError && /fetch|network|load/i.test(error.message)) return "offline";
  return null;
}

const COPY: Record<RecoveryKind, { title: string; body: string }> = {
  forbidden: {
    title: "Not allowed for your role",
    body: "Ask a workspace admin if that looks wrong.",
  },
  unavailable: {
    title: "Connection unavailable",
    body: "Try again in a moment.",
  },
  offline: {
    title: "You're offline",
    body: "Check your connection, then try again.",
  },
  validation: {
    title: "Something needs fixing",
    body: "Check the highlighted values and try again.",
  },
  conflict: {
    title: "Details have changed",
    body: "Refresh to see the latest version.",
  },
  unknown: {
    title: "Checking the outcome",
    body: "We'll check the recorded result rather than repeat the action.",
  },
};

const ICONS: Record<RecoveryKind, IconName> = {
  forbidden: "shield",
  unavailable: "clock",
  offline: "link",
  validation: "warning",
  conflict: "refresh",
  unknown: "search",
};

export function ErrorState({
  error,
  onRetry,
}: {
  error: unknown;
  onRetry?: () => void;
}): React.JSX.Element {
  const kind = recoveryKind(error);
  const copy = kind
    ? COPY[kind]
    : { title: "Something went wrong", body: "Try again in a moment." };
  return (
    <Card role="alert">
      <IconChip icon={kind ? ICONS[kind] : "warning"} tone="muted" className="mb-3" />
      <Text variant="heading" color="primary" as="h2">
        {copy.title}
      </Text>
      <Text variant="body" color="secondary" as="p" style={{ marginTop: 6 }}>
        {copy.body}
      </Text>
      {onRetry ? (
        <Button variant="secondary" size="md" onClick={onRetry} style={{ marginTop: 14 }}>
          Try again
        </Button>
      ) : null}
    </Card>
  );
}

export function EmptyState({
  icon,
  title,
  body,
  action,
}: {
  icon?: IconName;
  title: string;
  body?: string;
  action?: React.ReactNode;
}): React.JSX.Element {
  return (
    <Card>
      <SharedEmptyState icon={icon} title={title} body={body} action={action} />
    </Card>
  );
}
