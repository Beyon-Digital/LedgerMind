//! The phone's bottom tabs: icons only, each named for assistive technology.
//! One indicator slides between them, so a person sees where they came from as
//! well as where they are.

import { Icon } from "@finops/ui";

import { Link } from "../lib/router";
import type { NavEntry } from "./nav";

export function MobileTabBar({
  entries,
  active,
}: {
  entries: readonly NavEntry[];
  /** The open destination's id; no tab is marked when it is not one of these. */
  active: string | null;
}): React.JSX.Element {
  const index = entries.findIndex((entry) => entry.id === active);
  return (
    <nav className="lm-tabbar font-spec" aria-label="Primary mobile">
      <div className="lm-tabbar-track">
        <span
          aria-hidden="true"
          data-testid="tab-indicator"
          className="lm-tabbar-indicator"
          style={{
            width: `${100 / entries.length}%`,
            translate: `${Math.max(index, 0) * 100}% 0`,
            opacity: index < 0 ? 0 : 1,
          }}
        />
        {entries.map((entry) => (
          <Link
            key={entry.id}
            href={entry.href}
            className="lm-tab"
            title={entry.label}
            aria-current={active === entry.id ? "page" : undefined}
          >
            <span className="lm-tab-icon">
              <Icon name={entry.icon} size={20} />
            </span>
            <span className="sr-only">{entry.label}</span>
          </Link>
        ))}
      </div>
    </nav>
  );
}
