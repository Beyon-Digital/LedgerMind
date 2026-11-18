import { Badge } from "@astryxdesign/core/Badge";

import { sentenceCase } from "@/lib/format";

type Variant = "neutral" | "info" | "success" | "warning" | "error";

const variants: Record<string, Variant> = {
  ACTIVE: "success",
  TRIALING: "info",
  PROVISIONING: "info",
  PAST_DUE: "warning",
  SUSPENDED: "error",
  FAILED: "error",
  CANCELED: "neutral",
  ARCHIVED: "neutral",
};

/** Status is always shown as text, never by colour alone. */
export function StatusBadge({ status }: { status: string }) {
  return <Badge variant={variants[status] ?? "neutral"} label={sentenceCase(status)} />;
}

export function EnabledBadge({ enabled }: { enabled: boolean }) {
  return (
    <Badge variant={enabled ? "success" : "neutral"} label={enabled ? "Enabled" : "Disabled"} />
  );
}
