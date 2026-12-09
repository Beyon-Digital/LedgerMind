//! The phone's bottom bar: Home, Inbox, "+ New", Copilot and Menu, as large
//! icons. Each keeps its name for screen readers. The open screen's icon fills
//! and takes the accent; nothing is drawn behind it.

import { Menu, Plus } from "@finops/ui/icons";
import { Icon } from "@finops/ui";

import { Link } from "../lib/router";
import { COPILOT, HOME, INBOX, type Section } from "./nav";
import { NewMenu } from "./NewMenu";

/** The bar's five places, in order; the screens among them can be marked. */
const SLOTS: Array<Section | "new" | "menu"> = [HOME, INBOX, "new", COPILOT, "menu"];

export function MobileTabBar({
  active,
  count = 0,
  onMenu,
}: {
  /** The open section's id; no tab is marked when it is not one of these. */
  active: string | null;
  /** Items waiting in the Inbox. */
  count?: number;
  onMenu: () => void;
}): React.JSX.Element {
  return (
    <nav className="lm-tabbar font-spec" aria-label="Primary mobile">
      <div className="lm-tabbar-track">
        {SLOTS.map((slot) => {
          if (slot === "new") {
            return (
              <NewMenu key={slot} side="top" align="center">
                <button type="button" className="lm-tab lm-tab--new" title="New">
                  <span className="lm-tab-icon">
                    <Plus aria-hidden="true" />
                  </span>
                  <span className="sr-only">New</span>
                </button>
              </NewMenu>
            );
          }
          if (slot === "menu") {
            return (
              <button key={slot} type="button" className="lm-tab" title="Menu" onClick={onMenu}>
                <span className="lm-tab-icon">
                  <Menu aria-hidden="true" />
                </span>
                <span className="sr-only">Menu</span>
              </button>
            );
          }
          const waiting = slot.id === INBOX.id ? count : 0;
          return (
            <Link
              key={slot.id}
              href={slot.href}
              className="lm-tab"
              title={slot.label}
              aria-current={active === slot.id ? "page" : undefined}
            >
              <span className="lm-tab-icon">
                <Icon name={slot.icon} size={28} />
                {waiting > 0 ? (
                  <span aria-hidden="true" className="lm-tab-count">
                    {waiting}
                  </span>
                ) : null}
              </span>
              <span className="sr-only">{slot.label}</span>
              {waiting > 0 ? <span className="sr-only">{`, ${waiting} waiting`}</span> : null}
            </Link>
          );
        })}
      </div>
    </nav>
  );
}
