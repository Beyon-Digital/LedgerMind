import * as React from "react";

import { cn } from "../lib/utils";
import { Avatar } from "../components/badge";
import { IconButton } from "../components/button";
import { SearchField } from "../components/input";
import { sizing } from "@finops/design-tokens";

export interface TopBarProps extends React.HTMLAttributes<HTMLElement> {
  /** Search box value plumbing (command-K surfaces it). */
  searchValue?: string;
  onSearchChange?: (value: string) => void;
  searchPlaceholder?: string;
  onAskCopilot?: () => void;
  /** Notification / overflow icon button. */
  onMore?: () => void;
  user: { initials: string };
  onAvatarPress?: () => void;
  /** Compact variant renders a menu button + wordmark (mobile-web). */
  compact?: boolean;
  onMenuPress?: () => void;
  logo?: React.ReactNode;
}

/** TopBar — Figma organism: 64h surface/primary + border; left search
 * (320w h40), right "Ask Copilot" + IconButton + Avatar 32. The compact
 * variant is the mobile-web top bar (menu + mark + avatar). */
export function TopBar({
  searchValue,
  onSearchChange,
  searchPlaceholder = "Search transactions…",
  onAskCopilot,
  onMore,
  user,
  onAvatarPress,
  compact = false,
  onMenuPress,
  logo,
  className,
  style,
  ...props
}: TopBarProps) {
  return (
    <header
      className={cn("fu-reset", className)}
      style={{
        display: "flex",
        alignItems: "center",
        gap: 12,
        height: sizing.topbar,
        padding: "0 20px",
        background: "var(--lm-surface-primary)",
        borderBottom: "1px solid var(--lm-border-default)",
        flex: "none",
        ...style,
      }}
      {...props}
    >
      {compact ? (
        <>
          <IconButton
            icon="menu"
            aria-label="Open navigation"
            variant="ghost"
            size="md"
            onClick={onMenuPress}
          />
          {logo}
          <span style={{ flex: 1 }} />
          <button
            type="button"
            onClick={onAvatarPress}
            aria-label="Account"
            style={{ border: "none", background: "none", padding: 0, cursor: "pointer" }}
          >
            <Avatar initials={user.initials} size="md" />
          </button>
        </>
      ) : (
        <>
          <SearchField
            value={searchValue}
            onChange={(e) => onSearchChange?.(e.currentTarget.value)}
            placeholder={searchPlaceholder}
            size="lg"
            style={{ width: 320 }}
          />
          <span style={{ flex: 1 }} />
          {onAskCopilot ? (
            <button
              type="button"
              className="fu-link fu-reset fu-focusable"
              style={{ display: "inline-flex", alignItems: "center", gap: 6 }}
              onClick={onAskCopilot}
            >
              Ask Copilot
            </button>
          ) : null}
          {onMore ? (
            <IconButton
              icon="more"
              aria-label="More actions"
              variant="ghost"
              size="md"
              onClick={onMore}
            />
          ) : null}
          <button
            type="button"
            onClick={onAvatarPress}
            aria-label="Account"
            style={{ border: "none", background: "none", padding: 0, cursor: "pointer" }}
          >
            <Avatar initials={user.initials} size="md" />
          </button>
        </>
      )}
    </header>
  );
}
