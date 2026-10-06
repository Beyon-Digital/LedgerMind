import * as React from "react";

import { cn } from "../lib/utils";
import { Icon } from "./icon";
import { Avatar } from "./badge";
import type { IconName } from "@finops/icons";

export type NavItemLayout = "row" | "tab" | "rail";

export interface NavItemProps extends Omit<React.AnchorHTMLAttributes<HTMLAnchorElement>, "href"> {
  icon: IconName;
  label: string;
  selected?: boolean;
  /** Rendered by the router — anchor by default. */
  href?: string;
  onNavigate?: () => void;
  /** Figma `molecule.nav-item` v2.0.1 styles — `row` = wide sidebar,
   * `rail` = 88px medium rail (icon-only), `tab` = compact bottom tab. */
  layout?: NavItemLayout;
}

/** NavItem — Figma molecule v2.0.1 (row/tab/rail):
 * selected = accent-subtle bg + accent-strong fg. */
export const NavItem = React.forwardRef<HTMLAnchorElement, NavItemProps>(
  (
    { icon, label, selected = false, href, onNavigate, layout = "row", className, style, ...props },
    ref,
  ) => {
    if (layout === "rail") {
      return (
        <a
          ref={ref}
          href={href}
          aria-current={selected ? "page" : undefined}
          aria-label={label}
          title={label}
          className={cn("fu-navitem fu-navitem--rail fu-focusable", selected && "fu-navitem--selected", className)}
          style={style}
          onClick={onNavigate}
          {...props}
        >
          <Icon name={icon} size={20} />
        </a>
      );
    }
    if (layout === "tab") {
      return (
        <a
          ref={ref}
          href={href}
          aria-current={selected ? "page" : undefined}
          className={cn("fu-navtab fu-focusable", selected && "fu-navtab--selected", className)}
          style={style}
          onClick={onNavigate}
          {...props}
        >
          <Icon name={icon} size={20} />
          <span>{label}</span>
        </a>
      );
    }
    return (
      <a
        ref={ref}
        href={href}
        aria-current={selected ? "page" : undefined}
        className={cn("fu-navitem fu-focusable", selected && "fu-navitem--selected", className)}
        style={{ height: 44, ...style }}
        onClick={onNavigate}
        {...props}
      >
        <Icon name={icon} size={18} />
        <span>{label}</span>
      </a>
    );
  },
);
NavItem.displayName = "NavItem";

export interface WorkspaceSwitcherProps extends React.ButtonHTMLAttributes<HTMLButtonElement> {
  /** Workspace display name (e.g. "Beyond Digital"). */
  name: string;
  /** Secondary line (e.g. "India · INR"). */
  meta?: string;
  /** Avatar monogram (e.g. "BD"). */
  initials: string;
}

/** WorkspaceSwitcher — Figma sidebar card: h50 surface/secondary r12,
 * accent Avatar 28 + name 12/18 + meta 11/16 tertiary + chevron. */
export const WorkspaceSwitcher = React.forwardRef<HTMLButtonElement, WorkspaceSwitcherProps>(
  ({ name, meta, initials, className, style, type = "button", ...props }, ref) => {
    return (
      <button
        ref={ref}
        type={type}
        className={cn("fu-reset fu-focusable", className)}
        style={{
          display: "flex",
          alignItems: "center",
          gap: 10,
          width: "100%",
          height: 50,
          padding: "0 10px",
          borderRadius: 12,
          border: "none",
          background: "var(--lm-surface-secondary)",
          cursor: "pointer",
          textAlign: "left",
          ...style,
        }}
        {...props}
      >
        <Avatar initials={initials} size="sm" tone="accent" />
        <span style={{ flex: 1, minWidth: 0 }}>
          <span
            style={{
              display: "block",
              fontSize: 12,
              lineHeight: "18px",
              fontWeight: 600,
              color: "var(--lm-text-primary)",
              overflow: "hidden",
              textOverflow: "ellipsis",
              whiteSpace: "nowrap",
            }}
          >
            {name}
          </span>
          {meta ? (
            <span
              style={{
                display: "block",
                fontSize: 11,
                lineHeight: "16px",
                color: "var(--lm-text-tertiary)",
                overflow: "hidden",
                textOverflow: "ellipsis",
                whiteSpace: "nowrap",
              }}
            >
              {meta}
            </span>
          ) : null}
        </span>
        <Icon name="chevron-down" size={16} style={{ color: "var(--lm-text-tertiary)" }} />
      </button>
    );
  },
);
WorkspaceSwitcher.displayName = "WorkspaceSwitcher";
