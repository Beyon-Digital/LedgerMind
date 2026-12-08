import { Badge } from "@astryxdesign/core/Badge";
import {
  Archive,
  CircleAlert,
  CircleCheck,
  CircleMinus,
  CirclePause,
  CircleX,
  Clock,
  Loader,
  type LucideIcon,
} from "lucide-react";

import { sentenceCase } from "@/lib/format";

type Variant = "neutral" | "info" | "success" | "warning" | "error";

const statuses: Record<string, [Variant, LucideIcon]> = {
  ACTIVE: ["success", CircleCheck],
  TRIALING: ["info", Clock],
  PROVISIONING: ["info", Loader],
  PAST_DUE: ["warning", CircleAlert],
  SUSPENDED: ["error", CirclePause],
  FAILED: ["error", CircleX],
  CANCELED: ["neutral", CircleMinus],
  ARCHIVED: ["neutral", Archive],
  INACTIVE: ["neutral", CircleMinus],
};

/** Status is always shown as text and a shape, never by colour alone. */
export function StatusBadge({ status }: { status: string }) {
  const [variant, Icon] = statuses[status] ?? ["neutral", CircleMinus];
  return (
    <Badge
      variant={variant}
      label={sentenceCase(status)}
      icon={<Icon aria-hidden="true" size={12} />}
    />
  );
}

export function EnabledBadge({ enabled }: { enabled: boolean }) {
  const Icon = enabled ? CircleCheck : CircleMinus;
  return (
    <Badge
      variant={enabled ? "success" : "neutral"}
      label={enabled ? "Enabled" : "Disabled"}
      icon={<Icon aria-hidden="true" size={12} />}
    />
  );
}
