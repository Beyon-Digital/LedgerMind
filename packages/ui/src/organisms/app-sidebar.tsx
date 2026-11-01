import * as React from "react";

import { cn } from "../lib/utils";
import { Avatar } from "../components/badge";
import { Button } from "../components/button";
import { NavItem, WorkspaceSwitcher } from "../components/nav-item";
import { Text } from "../components/surface";
import { sizing } from "@finops/design-tokens";
import type { IconName } from "@finops/icons";

export interface NavGroupSpec {
  /** Overline label ("WORKSPACE", "MONEY IN", …) — omitted for flat groups. */
  label?: string;
  items: Array<{
    id: string;
    label: string;
    icon: IconName;
    href: string;
    badge?: number;
  }>;
}

/** Folded-ledger mark, shared by public, authentication and workspace chrome. */
export function LogoMark({ size = 34 }: { size?: number }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 64 64"
      fill="none"
      aria-hidden="true"
      focusable="false"
      style={{ flex: "none" }}
    >
      <rect x="3" y="3" width="58" height="58" rx="17" fill="var(--lm-accent-default)" />
      <path d="M19 17H36L45 26V47H19V17Z" fill="var(--lm-surface-primary)" />
      <path d="M36 17V26H45" fill="var(--lm-accent-subtle)" />
      <path
        d="M24 28V41H38M29 28V35H38"
        stroke="var(--lm-accent-default)"
        strokeWidth="3"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      <path
        d="M15 20V46"
        stroke="var(--lm-surface-primary)"
        strokeWidth="2"
        strokeLinecap="round"
        opacity=".7"
      />
      <path d="M24 20H28V24H24Z" fill="var(--lm-accent-default)" />
    </svg>
  );
}

export interface AppSidebarProps extends React.HTMLAttributes<HTMLElement> {
  groups: NavGroupSpec[];
  /** Currently-active route id (NavItem ids). */
  activeId: string;
  workspace: { name: string; meta?: string; initials: string };
  onWorkspacePress?: () => void;
  user: { name: string; role?: string; initials: string };
  onCopilotOpen?: () => void;
  /** Sidebar width — 248 per Figma. */
  width?: number;
  onNavigate?: (href: string, id: string) => void;
  /** Rendered as `as` children of nav anchors when provided. */
  renderLink?: (item: NavGroupSpec["items"][number], children: React.ReactNode) => React.ReactNode;
}

/** AppSidebar — Figma organism: 248w bg/subtle, pad x8 y12, LM mark +
 * LedgerMind title, workspace card, grouped nav, "Open Copilot" secondary
 * action, user card at the foot. */
export function AppSidebar({
  groups,
  activeId,
  workspace,
  onWorkspacePress,
  user,
  onCopilotOpen,
  width = sizing.sidebar,
  onNavigate,
  renderLink,
  className,
  style,
  ...props
}: AppSidebarProps) {
  return (
    <nav
      aria-label="Primary"
      className={cn("fu-reset fu-scroll", className)}
      style={{
        display: "flex",
        flexDirection: "column",
        width,
        flex: "none",
        height: "100%",
        background: "var(--lm-bg-subtle)",
        borderRight: "1px solid var(--lm-border-default)",
        padding: "12px 8px",
        overflowY: "auto",
        ...style,
      }}
      {...props}
    >
      <div
        className="fu-reset"
        style={{ display: "flex", alignItems: "center", gap: 10, padding: "4px 8px" }}
      >
        <LogoMark />
        <Text variant="headingSm" color="primary">
          LedgerMind
        </Text>
      </div>
      <div style={{ marginTop: 10, marginBottom: 4 }}>
        <WorkspaceSwitcher
          name={workspace.name}
          meta={workspace.meta}
          initials={workspace.initials}
          onClick={onWorkspacePress}
        />
      </div>
      <div className="fu-reset" style={{ flex: 1, marginTop: 10 }}>
        {groups.map((group, gi) => (
          <div key={group.label ?? `group-${gi}`} style={{ marginTop: gi === 0 ? 0 : 18 }}>
            {group.label ? (
              <Text
                variant="caption"
                color="tertiary"
                style={{
                  display: "block",
                  padding: "0 10px",
                  marginBottom: 6,
                  textTransform: "uppercase",
                }}
              >
                {group.label}
              </Text>
            ) : null}
            <div style={{ display: "flex", flexDirection: "column", gap: 2 }}>
              {group.items.map((item) => {
                const nav = (
                  <NavItem
                    key={item.id}
                    icon={item.icon}
                    label={item.label}
                    selected={item.id === activeId}
                    href={renderLink ? undefined : item.href}
                    onNavigate={renderLink ? undefined : () => onNavigate?.(item.href, item.id)}
                  />
                );
                return renderLink ? (
                  <React.Fragment key={item.id}>{renderLink(item, nav)}</React.Fragment>
                ) : (
                  nav
                );
              })}
            </div>
          </div>
        ))}
      </div>
      {onCopilotOpen ? (
        <Button
          variant="secondary"
          size="md"
          block
          icon="sparkles"
          onClick={onCopilotOpen}
          style={{ marginTop: 14 }}
        >
          Open Copilot
        </Button>
      ) : null}
      <div
        className="fu-reset"
        style={{
          display: "flex",
          alignItems: "center",
          gap: 10,
          padding: "12px 8px 0",
          marginTop: 12,
          borderTop: "1px solid var(--lm-border-default)",
        }}
      >
        <Avatar initials={user.initials} size="md" />
        <div style={{ flex: 1, minWidth: 0 }}>
          <Text variant="smallMedium" color="primary" truncate>
            {user.name}
          </Text>
          {user.role ? (
            <Text variant="caption" color="tertiary" truncate>
              {user.role}
            </Text>
          ) : null}
        </div>
      </div>
    </nav>
  );
}
