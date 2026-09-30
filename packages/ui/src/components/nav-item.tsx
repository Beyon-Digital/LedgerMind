import * as React from "react";

import { cn } from "../lib/utils";
import { Icon } from "./icon";
import { Avatar } from "./badge";
import type { IconName } from "@finops/icons";

export interface NavItemProps extends Omit<React.AnchorHTMLAttributes<HTMLAnchorElement>, "href"> {
  icon: IconName;
  label: string;
  selected?: boolean;
  /** Rendered by the router — anchor by default. */
  href?: string;
  onNavigate?: () => void;
}

/** NavItem — Figma molecule: h40 row, gap10 px10 r12, 18px icon,
 * selected = accent-subtle bg + accent-strong text. */
export const NavItem = React.forwardRef<HTMLAnchorElement, NavItemProps>(
  ({ icon, label, selected = false, href, onNavigate, className, style, ...props }, ref) => {
    return (
      <a
        ref={ref}
        href={href}
        aria-current={selected ? "page" : undefined}
        className={cn("fu-navitem fu-focusable", selected && "fu-navitem--selected", className)}
        style={{ height: 40, ...style }}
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
