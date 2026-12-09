//! One summary fact of a record or a report, with a picture beside its label so
//! it is found by sight. Goes inside a `<dl>`; the value is the `<dd>` content.

import type { IconName } from "@finops/icons";
import { IconChip } from "@finops/ui/primitives";

export function IconFact({
  icon,
  initials,
  label,
  children,
  valueClassName = "text-sm text-text",
}: {
  icon?: IconName;
  /** Two letters when the fact names a person or company. */
  initials?: string;
  label: string;
  children: React.ReactNode;
  valueClassName?: string;
}): React.JSX.Element {
  return (
    <div className="flex flex-col gap-1">
      <dt className="flex items-center gap-2 text-xs text-text-3">
        <IconChip icon={icon} initials={initials} size="sm" tone="muted" />
        {label}
      </dt>
      <dd className={`m-0 pl-10 ${valueClassName}`}>{children}</dd>
    </div>
  );
}
