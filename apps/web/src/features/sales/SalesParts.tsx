//! Small shared piece of the sales screens: the status badge (an icon and words,
//! never colour alone).

import {
  Archive,
  Ban,
  CircleCheck,
  CircleDashed,
  PackageCheck,
  PackageOpen,
  type LucideIcon,
} from "@finops/ui/icons";
import { Badge } from "@finops/ui/primitives";

import { lifecycleView, type StatusIcon } from "./salesModel";
import type { SalesLifecycle } from "./salesApi";

const ICONS: Record<StatusIcon, LucideIcon> = {
  draft: CircleDashed,
  confirmed: CircleCheck,
  partial: PackageOpen,
  delivered: PackageCheck,
  closed: Archive,
  cancelled: Ban,
};

export function StatusBadge({ lifecycle }: { lifecycle: SalesLifecycle }): React.JSX.Element {
  const view = lifecycleView(lifecycle);
  const Icon = ICONS[view.icon];
  return (
    <Badge tone={view.tone} className="gap-1">
      <Icon aria-hidden="true" className="size-4 stroke-icon" />
      {view.label}
    </Badge>
  );
}
