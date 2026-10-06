import { ApiError } from "@finops/api-client";
import { Button, Surface, Text } from "@finops/ui";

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
    body: "Your account doesn't have permission for this action. Ask a workspace admin if that looks wrong.",
  },
  unavailable: {
    title: "Not enabled yet",
    body: "This capability isn't available for your workspace right now. What you already did is still safe.",
  },
  offline: {
    title: "You're offline",
    body: "We'll keep your work on this device. Reconnect to send it.",
  },
  validation: {
    title: "Something needs fixing",
    body: "A field didn't pass validation. Check the highlighted values and try again.",
  },
  conflict: {
    title: "Details have changed",
    body: "The record changed since you opened it. Refresh to see the latest version.",
  },
  unknown: {
    title: "Checking the outcome",
    body: "We couldn't confirm what happened. We'll check the recorded result rather than repeat the action.",
  },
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
  title,
  body,
  action,
}: {
  title: string;
  body: string;
  action?: React.ReactNode;
}): React.JSX.Element {
  return (
    <Card>
      <Text variant="heading" color="primary" as="h2">
        {title}
      </Text>
      <Text variant="body" color="secondary" as="p" style={{ marginTop: 6 }}>
        {body}
      </Text>
      {action ? <div style={{ marginTop: 14 }}>{action}</div> : null}
    </Card>
  );
}
