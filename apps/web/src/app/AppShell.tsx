import { useEffect, useState, useSyncExternalStore } from "react";
import { useQuery } from "@tanstack/react-query";

import {
  AppSidebar,
  Avatar,
  Badge,
  Modal,
  SearchField,
  Text,
  TopBar,
} from "@finops/ui";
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
import { navigate, usePathname } from "../lib/router";
import { isLocalRuntime } from "../lib/runtime-config";
import { useTheme } from "../design-system/theme";
import { activeNavEntry, NAV_GROUPS } from "./nav";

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
  onClick,
  disabled,
}: {
  label: string;
  meta?: string;
  onClick?: () => void;
  disabled?: boolean;
}): React.JSX.Element {
  return (
    <button
      type="button"
      role="menuitem"
      className="fu-reset fu-row fu-row--clickable"
      style={{ display: "flex", alignItems: "center", gap: 10, padding: "8px 10px", textAlign: "left" }}
      disabled={disabled}
      onClick={onClick}
    >
      <Text variant="small" color="primary" style={{ flex: 1 }}>
        {label}
      </Text>
      {meta ? (
        <Text variant="caption" color="tertiary">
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
            }}
          >
            <Avatar initials={label.slice(0, 2).toUpperCase()} size="sm" />
            <Text variant="smallMedium" color="primary" style={{ flex: 1 }} truncate>
              {label}
            </Text>
            {active ? <Badge tone="success">Current</Badge> : null}
          </button>
        );
      })}
    </div>
  );
}

export function AppShell({ children }: { children: React.ReactNode }): React.JSX.Element {
  const path = usePathname();
  const workspaceLabel = useWorkspaceLabel();
  const { mode, setMode } = useTheme();
  const [drawerOpen, setDrawerOpen] = useState(false);
  const [workspaceMenu, setWorkspaceMenu] = useState(false);
  const [accountMenu, setAccountMenu] = useState(false);
  const [searchOpen, setSearchOpen] = useState(false);
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "k") {
        event.preventDefault();
        setSearchOpen(true);
      }
      if (event.key === "Escape") setAccountMenu(false);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
  // Route changes dismiss the drawer (mobile) — desktop keeps it mounted.
  useEffect(() => {
    setDrawerOpen(false);
  }, [path]);

  const entry = activeNavEntry(path);
  const activeId = entry?.id ?? "overview";
  const groups = [
    ...NAV_GROUPS,
    {
      id: "app-tail",
      label: undefined,
      items: [
        { id: "copilot", label: "Copilot", href: "/app/copilot", icon: "sparkles" as const },
        { id: "settings", label: "Settings", href: "/app/settings", icon: "settings" as const },
      ],
    },
  ];
  const workspaceInitials = workspaceLabel.slice(0, 2).toUpperCase();
  const cycleTheme = () =>
    setMode(mode === "light" ? "dark" : mode === "dark" ? "system" : "light");
  const sidebar = (
    <AppSidebar
      groups={groups}
      activeId={activeId}
      workspace={{
        name: workspaceLabel,
        meta: isLocalRuntime() ? "Local · works offline" : "Active workspace",
        initials: workspaceInitials,
      }}
      onWorkspacePress={() => setWorkspaceMenu(true)}
      user={{
        name: isLocalRuntime() ? "Local user" : workspaceLabel,
        role: isLocalRuntime() ? "This device" : "Signed in",
        initials: workspaceInitials,
      }}
      onCopilotOpen={() => {
        setDrawerOpen(false);
        navigate("/app/copilot");
      }}
      onNavigate={(href) => {
        setDrawerOpen(false);
        navigate(href);
      }}
      style={{ position: "sticky", top: 0 }}
    />
  );
  const accountItems = (
    <>
      <MenuRow
        label="Theme"
        meta={mode}
        onClick={cycleTheme}
      />
      <MenuRow
        label="Workspace settings"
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
      <div className="lm-sidebar-desktop">{sidebar}</div>
      <div className="lm-frame">
        <TopBar
          className="lm-topbar-desktop"
          searchValue=""
          onSearchChange={() => setSearchOpen(true)}
          onAskCopilot={() => navigate("/app/copilot")}
          user={{ initials: workspaceInitials }}
          onAvatarPress={() => setAccountMenu(true)}
          onMore={() => setAccountMenu(true)}
        />
        <TopBar
          className="lm-topbar-mobile"
          compact
          onMenuPress={() => setDrawerOpen(true)}
          logo={
            <Text variant="headingSm" color="primary">
              {entry?.label ?? "LedgerMind"}
            </Text>
          }
          user={{ initials: workspaceInitials }}
          onAvatarPress={() => setAccountMenu(true)}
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
                minWidth: 200,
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
            className={
              path.startsWith("/app/copilot") ? "lm-content lm-content--flush" : "lm-content"
            }
          >
            {children}
          </div>
        </main>
      </div>
      {drawerOpen ? (
        <>
          <div
            className="lm-drawer-scrim"
            role="presentation"
            onMouseDown={() => setDrawerOpen(false)}
          />
          <div className="lm-drawer" role="dialog" aria-label="Navigation">
            {sidebar}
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
        <SearchField autoFocus placeholder="Try ‘journal entry’ or ‘receivables’" aria-label="Search" />
        <div style={{ display: "flex", flexDirection: "column", gap: 6, marginTop: 12 }}>
          {[
            { label: "Invoices", hint: "Search sales records", href: "/app/sales/invoices" },
            { label: "Banking", hint: "Review transactions", href: "/app/banking" },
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
            label="Ask Copilot"
            meta="Ask about your workspace"
            onClick={() => {
              setSearchOpen(false);
              navigate("/app/copilot");
            }}
          />
        </div>
      </Modal>
    </div>
  );
}
