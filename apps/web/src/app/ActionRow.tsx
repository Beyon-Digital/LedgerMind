//! One result in the search dialog: its picture, its name and a line about it.

import { Icon } from "@finops/ui";
import type { IconName } from "@finops/icons";

export function ActionRow({
  label,
  description,
  icon,
  onClick,
}: {
  label: string;
  description?: string;
  icon: IconName;
  onClick: () => void;
}): React.JSX.Element {
  return (
    <button type="button" className="lm-actionrow" onClick={onClick}>
      <Icon name={icon} size={18} />
      <span>
        <strong>{label}</strong>
        {description ? <small>{description}</small> : null}
      </span>
      <Icon name="chevron" size={14} />
    </button>
  );
}
