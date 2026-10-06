import { useEffect, useState, useSyncExternalStore } from "react";
import { useQuery } from "@tanstack/react-query";

import { Avatar, Badge, Icon, Modal, NavItem, SearchField, Text } from "@finops/ui";
import { LogoMark } from "@finops/ui";
import { breakpoints } from "@finops/design-tokens";
import type { IconName } from "@finops/icons";
import { accountingApi } from "../lib/accounting-api";
import {
  activeTenantId,
  activeWorkspace,
  clearWorkspace,
  onWorkspaceChange,
  selectWorkspace,
} from "../lib/active-workspace";
import { signOut } from "../lib/auth";
import { stale, workspaceKeys } from "../lib/query";
import { navigate, usePathname, Link } from "../lib/router";
import { isLocalRuntime } from "../lib/runtime-config";
import { useTheme } from "../design-system/theme";
import { activeDestination, activeNavEntry, DESTINATIONS, SECONDARY_ENTRIES } from "./nav";

type ShellMode = "compact" | "medium" | "wide";

/** matchMedia-driven breakpoint hook — compact <768, medium 768–1199,
 * wide ≥1200 (design-map `breakpoints`). */
function useShellMode(): ShellMode {
  return useSyncExternalStore(subscribeShellMode, shellMode, () => "wide");
}

const mediumQuery = `(min-width: ${breakpoints.mediumMin}px) and (max-width: ${breakpoints.mediumMax}px)`;
const wideQuery = `(min-width: ${breakpoints.wideMin}px)`;

function shellMode(): ShellMode {
  if (window.matchMedia(wideQuery).matches) return "wide";
  if (window.matchMedia(mediumQuery).matches) return "medium";
  return "compact";
}

function subscribeShellMode(onChange: () => void): () => void {
  const medium = window.matchMedia(mediumQuery);
  const wide = window.matchMedia(wideQuery);
  medium.addEventListener("change", onChange);
  wide.addEventListener("change", onChange);
  return () => {
    medium.removeEventListener("change", onChange);
    wide.removeEventListener("change", onChange);
  };
}

function useWorkspaceLabel(): string {
  const tenants = useQuery({
    queryKey: workspaceKeys.tenants(),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => accountingApi.tenants({ signal }),
  });
  const workspace = useSyncExternalStore(onWorkspaceChange, activeWorkspace);
  return (
    workspace?.label ??
    tenants.data?.tenant_mappings[0]?.label ??
    tenants.data?.tenant_mappings[0]?.name ??
    (isLocalRuntime() ? "Local workspace" : "Workspace")
  );
}

function MenuRow({
  label,
  meta,
  icon,
  onClick,
  disabled,
}: {
  label: string;
  meta?: string;
  icon?: IconName;
  onClick?: () => void;
  disabled?: boolean;
}): React.JSX.Element {
  return (
    <button
      type="button"
      role="menuitem"
      className="fu-reset fu-row fu-row--clickable"
      style={{
        display: "flex",
        alignItems: "center",
        gap: 10,
        padding: "10px 12px",
        textAlign: "left",
        border: "none",
        background: "none",
        width: "100%",
        borderRadius: 10,
      }}
      disabled={disabled}
      onClick={onClick}
    >
      {icon ? (
        <span style={{ color: "var(--lm-text-tertiary)", display: "inline-flex" }}>
          <Icon name={icon} size={16} />
        </span>
      ) : null}
      <Text variant="label" color="primary" style={{ flex: 1 }}>
        {label}
      </Text>
      {meta ? (
        <Text variant="small" color="tertiary">
          {meta}
        </Text>
      ) : null}
    </button>
  );
}

function WorkspaceMenu({ onClose }: { onClose: () => void }): React.JSX.Element {
  const tenants = useQuery({
    queryKey: workspaceKeys.tenants(),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => accountingApi.tenants({ signal }),
  });
  const current = activeTenantId();
  return (
    <div role="menu" aria-label="Workspaces">
      {(tenants.data?.tenant_mappings ?? []).length === 0 ? (
        <Text variant="small" color="tertiary" style={{ padding: "8px 0" }}>
          Loading workspaces…
        </Text>
      ) : null}
      {(tenants.data?.tenant_mappings ?? []).map((mapping) => {
        const label = mapping.label ?? mapping.name ?? mapping.tenant_id;
        const active = mapping.tenant_id === current;
        return (
          <button
            key={mapping.tenant_id}
            role="menuitem"
            type="button"
            onClick={() => {
              onClose();
              if (mapping.tenant_id !== current) selectWorkspace(mapping.tenant_id);
            }}
            className="fu-reset fu-row fu-row--clickable"
            style={{
              display: "flex",
              alignItems: "center",
              gap: 10,
              width: "100%",
              padding: "8px 10px",
              border: "none",
              textAlign: "left",
              background: "none",
            }}
          >
            <Avatar initials={label.slice(0, 2).toUpperCase()} size="sm" />
            <Text variant="label" color="primary" style={{ flex: 1 }} truncate>
              {label}
            </Text>
            {active ? <Badge tone="success">Current</Badge> : null}
          </button>
        );
      })}
    </div>
  );
}

/* ── Navigation chrome ─────────────────────────────────────────────── */

function WideSidebar({
  path,
  workspaceLabel,
  onWorkspacePress,
  onAccountPress,
}: {
  path: string;
  workspaceLabel: string;
  onWorkspacePress: () => void;
  onAccountPress: () => void;
}): React.JSX.Element {
  const active = activeDestination(path);
  return (
    <nav
      aria-label="Primary"
      className="lm-side lm-side--wide"
      style={{
        width: 232,
        flex: "none",
        display: "flex",
        flexDirection: "column",
        gap: 2,
        padding: "16px 12px",
        background: "var(--lm-surface-primary)",
        borderRight: "1px solid var(--lm-border-default)",
        overflowY: "auto",
        position: "sticky",
        top: 0,
        height: "100vh",
      }}
    >
      <Link href="/app/home" className="lm-brand">
        <LogoMark />
        <Text variant="label" color="primary">
          LedgerMind
        </Text>
      </Link>
      <div style={{ height: 12 }} />
      {DESTINATIONS.map((entry) => (
        <NavItem
          key={entry.id}
          layout="row"
          icon={entry.icon}
          label={entry.label}
          href={entry.href}
          selected={active === entry.id}
          onNavigate={() => navigate(entry.href)}
        />
      ))}
      <div
        role="separator"
        style={{
          height: 1,
          background: "var(--lm-border-default)",
          margin: "10px 4px",
        }}
      />
      {SECONDARY_ENTRIES.map((entry) => (
        <NavItem
          key={entry.id}
          layout="row"
          icon={entry.icon}
          label={entry.label}
          href={entry.href}
          selected={active === entry.id}
          onNavigate={() => navigate(entry.href)}
        />
      ))}
      <span style={{ flex: 1 }} />
      <button
        type="button"
        onClick={onWorkspacePress}
        aria-label="Switch workspace"
        className="fu-reset fu-focusable"
        style={{
          display: "flex",
          alignItems: "center",
          gap: 10,
          width: "100%",
          padding: "8px 10px",
          borderRadius: 12,
          border: "1px solid var(--lm-border-default)",
          background: "var(--lm-surface-secondary)",
          cursor: "pointer",
          textAlign: "left",
        }}
      >
        <Avatar initials={workspaceLabel.slice(0, 2).toUpperCase()} size="sm" tone="accent" />
        <span style={{ flex: 1, minWidth: 0 }}>
          <Text variant="label" color="primary" truncate>
            {workspaceLabel}
          </Text>
          <Text variant="small" color="tertiary" truncate>
            {isLocalRuntime() ? "Local · works offline" : "Active workspace"}
          </Text>
        </span>
      </button>
      <button
        type="button"
        onClick={onAccountPress}
        aria-label="Account"
        className="fu-reset fu-focusable"
        style={{
          display: "flex",
          alignItems: "center",
          gap: 10,
          width: "100%",
          padding: "8px 10px",
          marginTop: 8,
          borderRadius: 12,
          border: "none",
          background: "transparent",
          cursor: "pointer",
          textAlign: "left",
        }}
      >
        <Avatar initials={workspaceLabel.slice(0, 2).toUpperCase()} size="sm" />
        <Text variant="small" color="secondary" truncate style={{ flex: 1 }}>
          {isLocalRuntime() ? "Local user" : "Account"}
        </Text>
      </button>
    </nav>
  );
}

function MediumRail({
  path,
  onAccountPress,
}: {
  path: string;
  onAccountPress: () => void;
}): React.JSX.Element {
  const active = activeDestination(path);
  return (
    <nav
      aria-label="Primary"
      className="lm-side lm-side--rail"
      style={{
        width: 88,
        flex: "none",
        display: "flex",
        flexDirection: "column",
        alignItems: "center",
        gap: 4,
        padding: "16px 0",
        background: "var(--lm-surface-primary)",
        borderRight: "1px solid var(--lm-border-default)",
        position: "sticky",
        top: 0,
        height: "100vh",
        overflowY: "auto",
      }}
    >
      <Link href="/app/home" className="lm-brand" aria-label="LedgerMind home">
        <LogoMark />
      </Link>
      <div style={{ height: 16 }} />
      {DESTINATIONS.map((entry) => (
        <NavItem
          key={entry.id}
          layout="rail"
          icon={entry.icon}
          label={entry.label}
          href={entry.href}
          selected={active === entry.id}
          onNavigate={() => navigate(entry.href)}
        />
      ))}
      <div
        role="separator"
        style={{ width: 32, height: 1, background: "var(--lm-border-default)", margin: "8px 0" }}
      />
      {SECONDARY_ENTRIES.map((entry) => (
        <NavItem
          key={entry.id}
          layout="rail"
          icon={entry.icon}
          label={entry.label}
          href={entry.href}
          selected={active === entry.id}
          onNavigate={() => navigate(entry.href)}
        />
      ))}
      <span style={{ flex: 1 }} />
      <button
        type="button"
        onClick={onAccountPress}
        aria-label="Account"
        className="fu-reset fu-focusable"
        style={{ border: "none", background: "none", padding: 0, cursor: "pointer" }}
      >
        <Avatar initials="LM" size="md" />
      </button>
    </nav>
  );
}

function CompactBottomNav({ path }: { path: string }): React.JSX.Element {
  const active = activeDestination(path);
  return (
    <nav
      aria-label="Primary"
      className="lm-bottomnav"
      style={{
        position: "fixed",
        left: 0,
        right: 0,
        bottom: 0,
        zIndex: 50,
        display: "flex",
        alignItems: "stretch",
        justifyContent: "space-around",
        height: "calc(64px + env(safe-area-inset-bottom, 0px))",
        paddingBottom: "env(safe-area-inset-bottom, 0px)",
        background: "var(--lm-surface-primary)",
        borderTop: "1px solid var(--lm-border-default)",
      }}
    >
      {DESTINATIONS.map((entry) => (
        <NavItem
          key={entry.id}
          layout="tab"
          icon={entry.icon}
          label={entry.label}
          href={entry.href}
          selected={active === entry.id}
          onNavigate={() => navigate(entry.href)}
        />
      ))}
    </nav>
  );
}

/** Context bar — scoped context header: workspace chip + current section
 * title + search trigger + avatar. Compact mode renders the workspace
 * chip + title only (menu opens the More sheet). */
function ContextBar({
  path,
  workspaceLabel,
  mode,
  onSearch,
  onAvatarPress,
  onMorePress,
}: {
  path: string;
  workspaceLabel: string;
  mode: ShellMode;
  onSearch: () => void;
  onAvatarPress: () => void;
  onMorePress: () => void;
}): React.JSX.Element {
  const entry = activeNavEntry(path);
  const title = entry?.label ?? "LedgerMind";
  return (
    <header
      className="lm-contextbar"
      style={{
        display: "flex",
        alignItems: "center",
        gap: 12,
        height: 64,
        padding: mode === "compact" ? "0 16px" : "0 24px",
        background: "var(--lm-surface-primary)",
        borderBottom: "1px solid var(--lm-border-default)",
        flex: "none",
      }}
    >
      {mode === "compact" ? (
        <>
          <button
            type="button"
            onClick={onMorePress}
            aria-label="More"
            className="fu-reset fu-focusable"
            style={{
              border: "none",
              background: "none",
              padding: 4,
              cursor: "pointer",
              color: "var(--lm-text-secondary)",
              display: "inline-flex",
            }}
          >
            <Icon name="menu" size={20} />
          </button>
          <Text variant="heading" color="primary" style={{ fontSize: 17, lineHeight: "24px" }}>
            {title}
          </Text>
          <span style={{ flex: 1 }} />
          <button
            type="button"
            onClick={onAvatarPress}
            aria-label="Account"
            style={{ border: "none", background: "none", padding: 0, cursor: "pointer" }}
          >
            <Avatar initials={workspaceLabel.slice(0, 2).toUpperCase()} size="md" />
          </button>
        </>
      ) : (
        <>
          <Text variant="heading" color="primary" style={{ fontSize: 17, lineHeight: "24px" }}>
            {title}
          </Text>
          <Text variant="small" color="tertiary" truncate>
            {workspaceLabel}
          </Text>
          <span style={{ flex: 1 }} />
          <button
            type="button"
            onClick={onSearch}
            className="fu-reset fu-focusable lm-searchbtn"
            aria-label="Search (Ctrl+K)"
            style={{
              display: "inline-flex",
              alignItems: "center",
              gap: 8,
              height: 40,
              padding: "0 12px",
              minWidth: 220,
              borderRadius: 12,
              border: "1px solid var(--lm-border-default)",
              background: "var(--lm-surface-secondary)",
              color: "var(--lm-text-tertiary)",
              cursor: "pointer",
            }}
          >
            <Icon name="search" size={16} />
            <Text variant="label" color="tertiary">
              Search or ask…
            </Text>
            <span style={{ flex: 1 }} />
            <Text variant="small" color="tertiary">
              ⌘K
            </Text>
          </button>
          <button
            type="button"
            onClick={onAvatarPress}
            aria-label="Account"
            style={{ border: "none", background: "none", padding: 0, cursor: "pointer" }}
          >
            <Avatar initials={workspaceLabel.slice(0, 2).toUpperCase()} size="md" />
          </button>
        </>
      )}
    </header>
  );
}

export function AppShell({ children }: { children: React.ReactNode }): React.JSX.Element {
  const path = usePathname();
  const mode = useShellMode();
  const workspaceLabel = useWorkspaceLabel();
  const { mode: themeMode, setMode } = useTheme();
  const [moreOpen, setMoreOpen] = useState(false);
  const [workspaceMenu, setWorkspaceMenu] = useState(false);
  const [accountMenu, setAccountMenu] = useState(false);
  const [searchOpen, setSearchOpen] = useState(false);
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "k") {
        event.preventDefault();
        setSearchOpen(true);
      }
      if (event.key === "Escape") {
        setAccountMenu(false);
        setMoreOpen(false);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
  useEffect(() => {
    setMoreOpen(false);
  }, [path]);

  const cycleTheme = () =>
    setMode(themeMode === "light" ? "dark" : themeMode === "dark" ? "system" : "light");
  const accountItems = (
    <>
      <MenuRow label="Theme" meta={themeMode} onClick={cycleTheme} />
      <MenuRow
        label="Workspace settings"
        icon="settings"
        onClick={() => {
          setAccountMenu(false);
          navigate("/app/settings");
        }}
      />
      <MenuRow
        label="Sign out"
        disabled={isLocalRuntime()}
        onClick={() => {
          setAccountMenu(false);
          signOut();
          clearWorkspace();
          navigate("/");
        }}
      />
    </>
  );

  return (
    <div className="lm-shell">
      {mode === "wide" ? (
        <WideSidebar
          path={path}
          workspaceLabel={workspaceLabel}
          onWorkspacePress={() => setWorkspaceMenu(true)}
          onAccountPress={() => setAccountMenu(true)}
        />
      ) : null}
      {mode === "medium" ? (
        <MediumRail path={path} onAccountPress={() => setAccountMenu(true)} />
      ) : null}
      <div className="lm-frame">
        <ContextBar
          path={path}
          workspaceLabel={workspaceLabel}
          mode={mode}
          onSearch={() => setSearchOpen(true)}
          onAvatarPress={() => setAccountMenu(true)}
          onMorePress={() => setMoreOpen(true)}
        />
        {accountMenu ? (
          <>
            <div
              className="fu-modal-scrim"
              style={{ background: "transparent", zIndex: 69 }}
              role="presentation"
              onMouseDown={() => setAccountMenu(false)}
            />
            <div
              role="menu"
              aria-label="Account"
              style={{
                position: "fixed",
                top: 60,
                right: 16,
                zIndex: 70,
                background: "var(--lm-surface-elevated)",
                border: "1px solid var(--lm-border-default)",
                borderRadius: 14,
                boxShadow: "var(--lm-shadow-lg)",
                padding: 6,
                minWidth: 220,
                display: "flex",
                flexDirection: "column",
                gap: 2,
              }}
            >
              {accountItems}
            </div>
          </>
        ) : null}
        <main className="lm-main">
          <div
            className={path.startsWith("/app/ask") ? "lm-content lm-content--flush" : "lm-content"}
          >
            {children}
          </div>
        </main>
      </div>
      {mode === "compact" ? <CompactBottomNav path={path} /> : null}
      {moreOpen ? (
        <>
          <div
            className="lm-drawer-scrim"
            role="presentation"
            onMouseDown={() => setMoreOpen(false)}
          />
          <div
            className="lm-moresheet"
            role="dialog"
            aria-label="More"
            style={{
              position: "fixed",
              left: 0,
              right: 0,
              bottom: 0,
              zIndex: 61,
              background: "var(--lm-surface-primary)",
              borderTop: "1px solid var(--lm-border-default)",
              borderRadius: "20px 20px 0 0",
              boxShadow: "var(--lm-shadow-xl)",
              padding: "12px 12px calc(16px + env(safe-area-inset-bottom, 0px))",
              display: "flex",
              flexDirection: "column",
              gap: 2,
            }}
          >
            {SECONDARY_ENTRIES.map((entry) => (
              <MenuRow
                key={entry.id}
                label={entry.label}
                icon={entry.icon}
                onClick={() => {
                  setMoreOpen(false);
                  navigate(entry.href);
                }}
              />
            ))}
            <div
              role="separator"
              style={{ height: 1, background: "var(--lm-border-default)", margin: "8px 4px" }}
            />
            <MenuRow label="Theme" meta={themeMode} icon="refresh" onClick={cycleTheme} />
          </div>
        </>
      ) : null}
      <Modal
        open={workspaceMenu}
        title="Switch workspace"
        description="Queries restart against the selected tenant."
        onClose={() => setWorkspaceMenu(false)}
      >
        <WorkspaceMenu onClose={() => setWorkspaceMenu(false)} />
      </Modal>
      <Modal
        open={searchOpen}
        title="Search LedgerMind"
        description="Jump to a record, report, or action."
        onClose={() => setSearchOpen(false)}
      >
        <SearchField
          autoFocus
          placeholder="Try ‘journal entry’ or ‘receivables’"
          aria-label="Search"
        />
        <div style={{ display: "flex", flexDirection: "column", gap: 6, marginTop: 12 }}>
          {[
            {
              label: "Money coming in",
              hint: "Invoices and receipts",
              href: "/app/money/incoming",
            },
            { label: "Bank activity", hint: "Review transactions", href: "/app/money/bank" },
            { label: "More tools", hint: "Expert surfaces", href: "/app/tools" },
          ].map((target) => (
            <MenuRow
              key={target.href}
              label={target.label}
              meta={target.hint}
              onClick={() => {
                setSearchOpen(false);
                navigate(target.href);
              }}
            />
          ))}
          <MenuRow
            label="Ask LedgerMind"
            meta="Ask about your workspace"
            icon="ask"
            onClick={() => {
              setSearchOpen(false);
              navigate("/app/ask");
            }}
          />
        </div>
      </Modal>
    </div>
  );
}
