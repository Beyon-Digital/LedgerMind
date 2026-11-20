import {
  useCallback,
  useEffect,
  useMemo,
  useReducer,
  useRef,
  useState,
  useSyncExternalStore,
  type KeyboardEvent,
} from "react";
import { useQuery } from "@tanstack/react-query";
import { MessageSquare } from "lucide-react";
import {
  Avatar,
  Badge,
  Icon,
  IconButton,
  Modal,
  LogoMark,
  SearchField,
  Spinner,
  Text,
} from "@finops/ui";
import { Button, Dialog, DialogContent, Select, type SelectOption } from "@finops/ui/primitives";
import type { IconName } from "@finops/icons";
import { accountingApi } from "../lib/accounting-api";
import {
  activeTenantId,
  activeWorkspace,
  onWorkspaceChange,
  selectWorkspace,
} from "../lib/active-workspace";
import { signOut } from "../lib/auth";
import { useCopilotConversations } from "../lib/copilot-hooks";
import { stale, workspaceKeys } from "../lib/query";
import { navigate, usePathname, useSearch, Link } from "../lib/router";
import { isLocalRuntime } from "../lib/runtime-config";
import { queryError } from "../lib/ui-hooks";
import { useTheme } from "../design-system/theme";
import {
  clampPanelWidth,
  loadPanelPrefs,
  panelMode,
  panelReducer,
  savePanelPrefs,
} from "./copilot-dock";
import {
  CopilotContextProvider,
  useCopilotOpener,
  useCopilotRecordChip,
  type CopilotRequest,
} from "./copilot-context";
import { contextSearch } from "./copilot-record";
import { CopilotDock } from "./CopilotDock";
import {
  activeDestination,
  activeNavEntry,
  DESTINATIONS,
  SECONDARY_ENTRIES,
  TOOL_ENTRIES,
} from "./nav";
import { NotificationsBell } from "./NotificationsBell";
import { useViewport } from "./viewport";

const THEME_OPTIONS: readonly SelectOption[] = [
  { value: "system", label: "System" },
  { value: "light", label: "Light" },
  { value: "dark", label: "Dark" },
];

/** Where focus goes when an overlay that was opened from a control closes. */
function useOpener(): { remember: () => void; restore: (event: Event) => void } {
  const opener = useRef<HTMLElement | null>(null);
  return {
    remember: () => {
      opener.current =
        document.activeElement instanceof HTMLElement ? document.activeElement : null;
    },
    restore: (event) => {
      event.preventDefault();
      opener.current?.focus();
    },
  };
}

/** The shared modal supplies Escape/focus return; trap Tab inside its live controls. */
function containDialogFocus(event: KeyboardEvent<HTMLDivElement>): void {
  if (event.key !== "Tab") return;
  const controls = Array.from(
    event.currentTarget.querySelectorAll<HTMLElement>(
      'button:not([disabled]), a[href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex="0"]',
    ),
  );
  const first = controls[0];
  const last = controls[controls.length - 1];
  if (event.shiftKey && document.activeElement === first) {
    event.preventDefault();
    last?.focus();
  } else if (!event.shiftKey && document.activeElement === last) {
    event.preventDefault();
    first?.focus();
  }
}

function ActionRow({
  label,
  description,
  icon,
  onClick,
  disabled,
}: {
  label: string;
  description?: string;
  icon: IconName;
  onClick: () => void;
  disabled?: boolean;
}): React.JSX.Element {
  return (
    <button type="button" className="lm-actionrow" onClick={onClick} disabled={disabled}>
      <Icon name={icon} size={18} />
      <span>
        <strong>{label}</strong>
        {description ? <small>{description}</small> : null}
      </span>
      <Icon name="chevron" size={14} />
    </button>
  );
}

/** The shell, with the record a person has open held above the page and the docked
 * panel, so the composer's chip outlives the panel opening and closing. */
export function AppShell({ children }: { children: React.ReactNode }): React.JSX.Element {
  return (
    <CopilotContextProvider>
      <AppShellFrame>{children}</AppShellFrame>
    </CopilotContextProvider>
  );
}

function AppShellFrame({ children }: { children: React.ReactNode }): React.JSX.Element {
  const path = usePathname();
  const search = useSearch();
  const { width: viewport, compact } = useViewport();
  const workspace = useSyncExternalStore(onWorkspaceChange, activeWorkspace);
  const tenant = workspace?.tenant_id ?? "default";
  const tenants = useQuery({
    queryKey: workspaceKeys.tenants(),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => accountingApi.tenants({ signal }),
  });
  const workspaceLabel = workspace?.label ?? (isLocalRuntime() ? "Local workspace" : "Workspace");
  const conversations = useCopilotConversations();
  const chats = useMemo(
    () =>
      conversations.data?.pages
        .flatMap((page) => page.conversations)
        .filter((chat) => !chat.archived_at) ?? [],
    [conversations.data],
  );
  const currentConversation = new URLSearchParams(search).get("conversation");
  const active = activeDestination(path);
  const isChat = path === "/app/ask";
  const title = isChat ? "Copilot" : (activeNavEntry(path)?.label ?? "LedgerMind");
  const { mode: themeMode, setMode } = useTheme();
  const [sidebarCollapsed, setSidebarCollapsed] = useState(false);
  const [navigationOpen, setNavigationOpen] = useState(false);
  const [workspaceOpen, setWorkspaceOpen] = useState(false);
  const [accountOpen, setAccountOpen] = useState(false);
  const [searchOpen, setSearchOpen] = useState(false);
  const [searchText, setSearchText] = useState("");
  const searchRef = useRef<HTMLInputElement>(null);
  const [panel, dispatchPanel] = useReducer(panelReducer, undefined, () => {
    const prefs = loadPanelPrefs();
    return {
      open: prefs.open,
      width: clampPanelWidth(prefs.width, window.innerWidth),
      conversationId: null,
    };
  });
  // Set only when a person opens the panel, so a remembered-open panel does not
  // take focus when the page loads.
  const [focusDock, setFocusDock] = useState(false);
  const mode = panelMode(viewport);
  const recordChip = useCopilotRecordChip();
  const copilotControl = useRef<HTMLButtonElement>(null);
  const workspaceOpener = useOpener();
  const accountOpener = useOpener();
  const searchOpener = useOpener();
  const closeNavigation = useCallback(() => setNavigationOpen(false), []);

  useEffect(() => {
    savePanelPrefs({ open: panel.open, width: panel.width });
  }, [panel.open, panel.width]);
  // A narrower window may allow a narrower panel than the one remembered.
  useEffect(() => {
    dispatchPanel({ type: "resize", width: panel.width, viewport });
  }, [panel.width, viewport]);

  const dockVisible = mode === "docked" && panel.open && !isChat;
  // The request to take focus is spent once the panel has it, or once the panel
  // is gone, so a remount (the full-page Copilot, a narrower window, another
  // workspace) never pulls focus from wherever the person is.
  const dockFocused = useCallback(() => setFocusDock(false), []);
  useEffect(() => {
    if (!dockVisible) setFocusDock(false);
  }, [dockVisible]);
  /** The header control and Ctrl+J / ⌘J: dock the panel from 1280px, open the
   * full-page Copilot below it, and on that page return to its composer. */
  const openCopilot = useCallback(() => {
    if (isChat) {
      document.getElementById("copilot-message")?.focus();
    } else if (mode === "docked") {
      setFocusDock(!panel.open);
      dispatchPanel({ type: "toggle" });
    } else {
      // Below 1280px the record in context travels in the address.
      navigate(recordChip.record ? `/app/ask?${contextSearch(recordChip.record)}` : "/app/ask");
    }
  }, [isChat, mode, panel.open, recordChip.record]);
  const closeDock = useCallback(() => {
    dispatchPanel({ type: "close" });
    copilotControl.current?.focus();
  }, []);
  /** A page asked for Copilot on a record or on its add menu (Correct, "Ask
   * Copilot to do it", an empty state's "Hand Copilot a document"). Docked, the
   * panel opens and takes focus; below 1280px the full-page Copilot opens, with
   * the record in the address. */
  const handOff = useCallback(
    (request: CopilotRequest) => {
      if (isChat || (mode === "docked" && panel.open)) {
        document.getElementById("copilot-message")?.focus();
      } else if (mode === "docked") {
        setFocusDock(true);
        dispatchPanel({ type: "open" });
      } else {
        navigate(request.record ? `/app/ask?${contextSearch(request.record)}` : "/app/ask");
      }
    },
    [isChat, mode, panel.open],
  );
  useCopilotOpener(handOff);

  useEffect(() => {
    const onKey = (event: globalThis.KeyboardEvent) => {
      if (!(event.metaKey || event.ctrlKey) || event.altKey || event.shiftKey) return;
      const key = event.key.toLowerCase();
      if (key === "k") {
        event.preventDefault();
        setNavigationOpen(false);
        setAccountOpen(false);
        setSearchOpen((open) => !open);
      } else if (key === "j") {
        event.preventDefault();
        openCopilot();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [openCopilot]);
  useEffect(() => {
    setNavigationOpen(false);
  }, [path, search, compact]);
  useEffect(() => {
    if (!searchOpen) return;
    const frame = window.requestAnimationFrame(() => searchRef.current?.focus());
    return () => window.cancelAnimationFrame(frame);
  }, [searchOpen]);
  useEffect(() => {
    setSearchText("");
  }, [tenant]);
  useEffect(
    () =>
      onWorkspaceChange((change) => {
        if (change.switched) dispatchPanel({ type: "conversation", id: null });
        if (change.switched && window.location.pathname === "/app/ask") navigate("/app/ask");
      }),
    [],
  );

  const openSearch = () => {
    searchOpener.remember();
    setNavigationOpen(false);
    setSearchOpen(true);
  };
  const choosePage = (href: string) => {
    setSearchOpen(false);
    setNavigationOpen(false);
    navigate(href);
  };
  const searchable = [...DESTINATIONS, ...SECONDARY_ENTRIES, ...TOOL_ENTRIES].filter(
    (item, index, all) => all.findIndex((other) => other.href === item.href) === index,
  );
  const needle = searchText.trim().toLocaleLowerCase();
  const pageResults = searchable
    .filter((item) =>
      `${item.label} ${"blurb" in item ? item.blurb : ""}`.toLocaleLowerCase().includes(needle),
    )
    .slice(0, 8);
  const chatResults = needle
    ? chats
        .filter((chat) => (chat.title ?? "New conversation").toLocaleLowerCase().includes(needle))
        .slice(0, 6)
    : [];

  const sidebarContent = (
    <div className="lm-sidebar-content">
      <nav aria-label="Primary" className="lm-sidebar-nav">
        {DESTINATIONS.map((entry) => (
          <Link
            key={entry.id}
            href={entry.href}
            onClick={closeNavigation}
            className={`lm-navlink${active === entry.id ? " lm-navlink--active" : ""}`}
            aria-current={active === entry.id ? "page" : undefined}
          >
            <Icon name={entry.icon} size={18} />
            <span>{entry.label}</span>
          </Link>
        ))}
        <Link
          href="/app/tools"
          onClick={closeNavigation}
          className={`lm-navlink${active === "tools" ? " lm-navlink--active" : ""}`}
          aria-current={active === "tools" ? "page" : undefined}
        >
          <Icon name="menu" size={18} />
          <span>More tools</span>
        </Link>
      </nav>
      <nav className="lm-work-nav" aria-label="Workspaces">
        <h2>Workspaces</h2>
        {[
          { label: "Accounting", href: "/app/tools/accounting", icon: "book" as const },
          { label: "Documents", href: "/app/money/evidence", icon: "document" as const },
          { label: "Bank activity", href: "/app/money/bank", icon: "bank" as const },
          { label: "Reports", href: "/app/tools/reports", icon: "chart" as const },
        ].map((entry) => (
          <Link
            key={entry.href}
            href={entry.href}
            onClick={closeNavigation}
            className={`lm-navlink${path === entry.href ? " lm-navlink--active" : ""}`}
            aria-current={path === entry.href ? "page" : undefined}
          >
            <Icon name={entry.icon} size={18} />
            <span>{entry.label}</span>
          </Link>
        ))}
      </nav>
      <section className="lm-chat-history" aria-labelledby="sidebar-chats-title">
        <div className="lm-sidebar-section-head">
          <h2 id="sidebar-chats-title">Your chats</h2>
          <IconButton
            icon="plus"
            variant="ghost"
            size="sm"
            aria-label="New chat"
            onClick={() => choosePage("/app/ask")}
          />
        </div>
        <div className="lm-chat-history-list">
          {conversations.isLoading ? (
            <span className="lm-sidebar-hint" role="status">
              Loading chats…
            </span>
          ) : null}
          {conversations.error ? (
            <div className="lm-sidebar-hint" role="status">
              Chats could not load.
              <button
                className="fu-link"
                type="button"
                onClick={() => void conversations.refetch()}
              >
                Try again
              </button>
            </div>
          ) : null}
          {!conversations.isLoading && !conversations.error && chats.length === 0 ? (
            <p className="lm-sidebar-hint">Your conversations will appear here.</p>
          ) : null}
          {chats.map((chat) => (
            <Link
              key={chat.id}
              href={`/app/ask?conversation=${encodeURIComponent(chat.id)}`}
              onClick={closeNavigation}
              className={`lm-chatlink${isChat && currentConversation === chat.id ? " lm-chatlink--active" : ""}`}
              aria-current={isChat && currentConversation === chat.id ? "page" : undefined}
              title={chat.title ?? "New conversation"}
            >
              {chat.title ?? "New conversation"}
            </Link>
          ))}
          {conversations.hasNextPage ? (
            <button
              type="button"
              className="lm-sidebar-load"
              disabled={conversations.isFetchingNextPage}
              onClick={() => void conversations.fetchNextPage()}
            >
              {conversations.isFetchingNextPage ? "Loading…" : "Show older chats"}
            </button>
          ) : null}
        </div>
        <Link href="/app/ask/history" onClick={closeNavigation} className="lm-sidebar-history-all">
          View all chats <Icon name="chevron" size={12} />
        </Link>
      </section>
      <div className="lm-sidebar-foot">
        <button
          type="button"
          className="lm-workspace-button"
          onClick={() => {
            workspaceOpener.remember();
            setNavigationOpen(false);
            setWorkspaceOpen(true);
          }}
          aria-label="Switch workspace"
        >
          <Avatar initials={workspaceLabel.slice(0, 2).toUpperCase()} size="sm" />
          <span>
            <strong>{workspaceLabel}</strong>
            <small>{isLocalRuntime() ? "On this device" : "Active workspace"}</small>
          </span>
          <Icon name="down" size={14} />
        </button>
        <button
          type="button"
          className="lm-navlink"
          onClick={() => {
            accountOpener.remember();
            setNavigationOpen(false);
            setAccountOpen(true);
          }}
        >
          <Icon name="settings" size={18} />
          <span>Settings & account</span>
        </button>
      </div>
    </div>
  );

  return (
    <div className={`lm-shell${isChat ? " lm-shell--chat" : ""}`}>
      <a href="#workspace-content" className="lm-skiplink">
        Skip to content
      </a>
      {!compact && !sidebarCollapsed ? (
        <aside className="lm-sidebar" aria-label="Workspace sidebar">
          <div className="lm-sidebar-brand">
            <Link href="/app/ask" className="lm-brand">
              <LogoMark size={32} />
              <strong>LedgerMind</strong>
            </Link>
            <IconButton
              icon="menu"
              variant="ghost"
              aria-label="Collapse sidebar"
              onClick={() => setSidebarCollapsed(true)}
            />
          </div>
          <button type="button" className="lm-navlink lm-sidebar-search" onClick={openSearch}>
            <Icon name="search" size={18} />
            <span>Search</span>
            <kbd>⌘ K</kbd>
          </button>
          {sidebarContent}
        </aside>
      ) : null}
      <div className="lm-frame">
        <header className="lm-contextbar">
          {compact || sidebarCollapsed ? (
            <IconButton
              icon="menu"
              variant="ghost"
              aria-label="Open sidebar"
              onClick={() => (compact ? setNavigationOpen(true) : setSidebarCollapsed(false))}
            />
          ) : null}
          <span className="lm-context-title">{title}</span>
          <button
            type="button"
            className="lm-context-workspace"
            onClick={() => {
              workspaceOpener.remember();
              setWorkspaceOpen(true);
            }}
          >
            <span>{workspaceLabel}</span>
            <Icon name="down" size={12} />
          </button>
          <div className="lm-context-actions">
            {isChat ? (
              <Link href="/app/ask/settings" className="lm-header-link">
                AI settings
              </Link>
            ) : null}
            <Button
              ref={copilotControl}
              variant="secondary"
              size="compact"
              aria-label="Copilot"
              aria-pressed={!isChat && mode === "docked" ? dockVisible : undefined}
              aria-keyshortcuts="Control+J Meta+J"
              title="Copilot (Ctrl+J or ⌘J)"
              onClick={openCopilot}
            >
              <MessageSquare />
              <span className={compact ? "lm-sr-only" : undefined}>Copilot</span>
            </Button>
            <NotificationsBell />
            <IconButton
              icon="search"
              variant="ghost"
              aria-label="Search pages and chats (Ctrl+K)"
              onClick={openSearch}
            />
          </div>
        </header>
        <main id="workspace-content" tabIndex={-1} className="lm-main">
          <div key={tenant} className={isChat ? "lm-content lm-content--flush" : "lm-content"}>
            {children}
          </div>
        </main>
      </div>
      {dockVisible ? (
        <CopilotDock
          key={tenant}
          tenant={tenant}
          width={panel.width}
          viewport={viewport}
          conversationId={panel.conversationId}
          focusOnMount={focusDock}
          onFocused={dockFocused}
          onResize={(next) => dispatchPanel({ type: "resize", width: next, viewport })}
          onClose={closeDock}
          onConversation={(id) => dispatchPanel({ type: "conversation", id })}
          context={recordChip.record}
          onRemoveContext={recordChip.remove}
        />
      ) : null}
      {compact ? (
        <nav className="lm-mobile-nav" aria-label="Primary mobile">
          {DESTINATIONS.slice(0, 4).map((entry) => (
            <Link
              key={entry.id}
              href={entry.href}
              aria-current={active === entry.id ? "page" : undefined}
            >
              <Icon name={entry.icon} size={21} />
              <span>{entry.label}</span>
            </Link>
          ))}
        </nav>
      ) : null}
      <div className="lm-navigation-dialog" onKeyDown={containDialogFocus}>
        <Modal
          open={compact && navigationOpen}
          title="LedgerMind"
          onClose={closeNavigation}
          width={300}
        >
          <button type="button" className="lm-navlink lm-sidebar-search" onClick={openSearch}>
            <Icon name="search" size={18} />
            <span>Search pages and chats</span>
          </button>
          {sidebarContent}
        </Modal>
      </div>
      <Dialog open={workspaceOpen} onOpenChange={setWorkspaceOpen}>
        <DialogContent
          title="Switch workspace"
          description="Choose whose books you want to work on."
          onCloseAutoFocus={workspaceOpener.restore}
        >
          {tenants.isLoading ? <Spinner /> : null}
          {tenants.error ? (
            <p role="alert">
              {queryError(tenants.error)}{" "}
              <button type="button" className="fu-link" onClick={() => void tenants.refetch()}>
                Try again
              </button>
            </p>
          ) : null}
          {!tenants.isLoading && !tenants.error && !tenants.data?.tenant_mappings.length ? (
            <p>No workspaces yet. Add one to get started.</p>
          ) : null}
          {(tenants.data?.tenant_mappings ?? []).map((mapping) => {
            const label = mapping.label ?? mapping.name ?? mapping.tenant_id;
            return (
              <button
                key={mapping.tenant_id}
                type="button"
                className="lm-workspace-button"
                onClick={() => {
                  setWorkspaceOpen(false);
                  if (mapping.tenant_id !== activeTenantId()) {
                    selectWorkspace(mapping.tenant_id);
                    navigate("/app/ask");
                  }
                }}
              >
                <Avatar initials={label.slice(0, 2).toUpperCase()} size="sm" />
                <strong>{label}</strong>
                {mapping.tenant_id === tenant ? (
                  <Badge tone="neutral" className="lm-workspace-current">
                    Current
                  </Badge>
                ) : null}
              </button>
            );
          })}
          {isLocalRuntime() ? null : (
            <Button
              variant="secondary"
              onClick={() => {
                setWorkspaceOpen(false);
                navigate("/app/onboarding");
              }}
            >
              Add workspace
            </Button>
          )}
        </DialogContent>
      </Dialog>
      <Dialog open={accountOpen} onOpenChange={setAccountOpen}>
        <DialogContent title="Settings & account" onCloseAutoFocus={accountOpener.restore}>
          <div className="lm-settings-theme">
            <label htmlFor="shell-theme">Appearance</label>
            <Select
              id="shell-theme"
              value={themeMode}
              options={THEME_OPTIONS}
              onValueChange={(value) => setMode(value as "light" | "dark" | "system")}
            />
          </div>
          <ActionRow
            label="Workspace settings"
            description="Workspace preferences and connections"
            icon="settings"
            onClick={() => {
              setAccountOpen(false);
              navigate("/app/settings");
            }}
          />
          <ActionRow
            label="AI settings"
            description="Models, connections and private context"
            icon="ask"
            onClick={() => {
              setAccountOpen(false);
              navigate("/app/ask/settings");
            }}
          />
          {!isLocalRuntime() ? (
            <ActionRow
              label="Sign out"
              icon="back"
              onClick={() => {
                setAccountOpen(false);
                // The session lifecycle clears local state and owns provider
                // navigation; its signed-out notice exposes revocation errors.
                void signOut().catch(() => undefined);
              }}
            />
          ) : null}
        </DialogContent>
      </Dialog>
      <Dialog open={searchOpen} onOpenChange={setSearchOpen}>
        <DialogContent
          title="Search LedgerMind"
          description="Find a page or one of your recent chats."
          size="lg"
          onOpenAutoFocus={(event) => {
            event.preventDefault();
            searchRef.current?.focus();
          }}
          onCloseAutoFocus={searchOpener.restore}
        >
          <SearchField
            ref={searchRef}
            value={searchText}
            onChange={(event) => setSearchText(event.target.value)}
            placeholder="Search pages and chats"
            aria-label="Search pages and chats"
          />
          <div className="lm-search-results">
            {pageResults.length ? (
              <Text variant="caption" color="tertiary">
                Pages
              </Text>
            ) : null}
            {pageResults.map((entry) => (
              <ActionRow
                key={entry.href}
                label={entry.label}
                icon={entry.icon}
                onClick={() => choosePage(entry.href)}
              />
            ))}
            {chatResults.length ? (
              <Text variant="caption" color="tertiary">
                Recent chats
              </Text>
            ) : null}
            {chatResults.map((chat) => (
              <ActionRow
                key={chat.id}
                label={chat.title ?? "Conversation"}
                icon="ask"
                onClick={() => choosePage(`/app/ask?conversation=${encodeURIComponent(chat.id)}`)}
              />
            ))}
            {needle && pageResults.length === 0 && chatResults.length === 0 ? (
              <p className="lm-search-empty">No matching page or recent chat.</p>
            ) : null}
            {needle ? (
              <ActionRow
                label="Ask Copilot about this"
                description={searchText.trim()}
                icon="ask"
                onClick={() =>
                  choosePage(`/app/ask?prompt=${encodeURIComponent(searchText.trim())}`)
                }
              />
            ) : null}
          </div>
        </DialogContent>
      </Dialog>
    </div>
  );
}
