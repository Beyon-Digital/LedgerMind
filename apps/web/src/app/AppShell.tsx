import {
  useCallback,
  useEffect,
  useMemo,
  useReducer,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { useQuery } from "@tanstack/react-query";
import { ArrowLeft, MessageSquare, Plus } from "@finops/ui/icons";
import {
  Avatar,
  Badge,
  Icon,
  IconButton,
  LogoMark,
  PageHeaderSlotContext,
  SearchField,
  Spinner,
  Text,
} from "@finops/ui";
import {
  Button,
  Dialog,
  DialogContent,
  Drawer,
  DrawerContent,
  EmptyState,
  IconChip,
  Toaster,
} from "@finops/ui/primitives";
import { accountingApi } from "../lib/accounting-api";
import { screenKey } from "../lib/adaptive/screens";
import { recordVisit } from "../lib/adaptive/store";
import {
  activeTenantId,
  activeWorkspace,
  onWorkspaceChange,
  selectWorkspace,
} from "../lib/active-workspace";
import { useCopilotConversations } from "../lib/copilot-hooks";
import { useInboxCount } from "../lib/inbox-hooks";
import { useOpener } from "../lib/opener";
import { stale, workspaceKeys } from "../lib/query";
import { goBack, navigate, usePathname, useSearch, Link } from "../lib/router";
import { desktop } from "../lib/desktop";
import { isLocalRuntime } from "../lib/runtime-config";
import { queryError } from "../lib/ui-hooks";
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
import { parentScreen, showsBack } from "./back";
import { WorkspacePicker } from "../features/workspace/WorkspacePicker";
import { BackStepContext, type BackStep } from "./back-step";
import { shortcutGroups, useShortcuts, useShortcutsOn } from "./shortcuts";
import { ShortcutsHelp } from "./ShortcutsHelp";
import { SuggestedActions } from "./SuggestedActions";
import { contextSearch } from "./copilot-record";
import { CopilotDock } from "./CopilotDock";
import { COPILOT, HOME, INBOX, placeOf, searchablePages, SETTINGS } from "./nav";
import { ActionRow } from "./ActionRow";
import { RecordResults } from "./RecordResults";
import { NewMenu } from "./NewMenu";
import { NavLink, SectionNav } from "./SectionNav";
import { NotificationsBell } from "./NotificationsBell";
import { DrawerMenu } from "./MobileDrawer";
import { MobileTabBar } from "./MobileTabBar";
import { WorkspaceCard } from "./WorkspaceCard";
import { useDocumentTitle } from "./useDocumentTitle";
import { useSections } from "./useSections";
import { useViewport } from "./viewport";

/** The shell, with the record a person has open held above the page and the docked
 * panel, so the composer's chip outlives the panel opening and closing. */
/** The desktop app's other workspaces, on this computer and on servers. */
function DesktopWorkspaces({ onChoose }: { onChoose: () => void }): React.JSX.Element | null {
  const info = desktop.info();
  if (!info) return null;
  return (
    <>
      {info.places
        .filter((place) => !place.current)
        .map((place) => (
          <button
            key={place.id}
            type="button"
            className="lm-workspace-button"
            onClick={() => {
              onChoose();
              desktop.open(place.id);
            }}
          >
            <Avatar initials={place.name.slice(0, 2).toUpperCase()} size="sm" />
            <strong>{place.name}</strong>
            <Badge tone="neutral" className="lm-workspace-current">
              {place.server ? "On a server" : "On this computer"}
            </Badge>
          </button>
        ))}
      <Button
        variant="secondary"
        onClick={() => {
          onChoose();
          desktop.manage();
        }}
      >
        New workspace or server
      </Button>
    </>
  );
}

/** What finds the shortcuts in search. */
const SHORTCUT_WORDS = "keyboard shortcuts keys help";

/** The Copilot shortcut as this computer writes it. */
function shortcutHint(): string {
  return /mac|iphone|ipad/i.test(globalThis.navigator?.platform ?? "") ? "⌘J" : "Ctrl+J";
}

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
  const sections = useSections();
  const place = placeOf(path, search, sections);
  const inboxCount = useInboxCount();
  const isChat = path === "/app/ask";
  // The newest step the open screen holds, if any, is what Back leaves first.
  const [steps, setSteps] = useState<BackStep[]>([]);
  const registerStep = useCallback((step: BackStep) => {
    setSteps((open) => [...open, step]);
    return () => setSteps((open) => open.filter((other) => other !== step));
  }, []);
  const backStep = steps[steps.length - 1];
  const back = !!backStep || showsBack(path, search, compact);
  const screenName = place?.page?.label ?? place?.section.label;
  const title = screenName ?? "LedgerMind";
  useDocumentTitle(screenName);
  // The header repeats the picture of the screen's section.
  const screenIcon = place?.section.icon;
  const [sidebarCollapsed, setSidebarCollapsed] = useState(false);
  // The shared header: the open page draws its title and actions into these.
  const [titleSlot, setTitleSlot] = useState<HTMLElement | null>(null);
  const [actionsSlot, setActionsSlot] = useState<HTMLElement | null>(null);
  const [headerClaims, setHeaderClaims] = useState<string[]>([]);
  const claimHeader = useCallback((id: string) => {
    setHeaderClaims((claims) => [...claims, id]);
    return () => setHeaderClaims((claims) => claims.filter((claim) => claim !== id));
  }, []);
  const headerSlot = useMemo(
    () => ({
      title: titleSlot,
      actions: actionsSlot,
      owner: headerClaims[0] ?? null,
      claim: claimHeader,
    }),
    [titleSlot, actionsSlot, headerClaims, claimHeader],
  );
  const [navigationOpen, setNavigationOpen] = useState(false);
  const [workspaceOpen, setWorkspaceOpen] = useState(false);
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
  const searchOpener = useOpener();
  const closeNavigation = useCallback(() => setNavigationOpen(false), []);

  // Where the person goes, and from where, is what suggestions learn from.
  const cameFrom = useRef("");
  useEffect(() => {
    // Nothing is remembered until it is known whose books these are.
    if (!workspace) return;
    const here = screenKey(path);
    if (here === cameFrom.current) return;
    recordVisit(workspace.tenant_id, here, cameFrom.current);
    cameFrom.current = here;
  }, [path, workspace]);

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
  const needle = searchText.trim().toLocaleLowerCase();
  const pageResults = searchablePages(sections)
    .filter((item) => `${item.label} ${item.keywords}`.toLocaleLowerCase().includes(needle))
    // A name that matches comes before a keyword that does.
    .sort(
      (a, b) =>
        Number(b.label.toLocaleLowerCase().includes(needle)) -
        Number(a.label.toLocaleLowerCase().includes(needle)),
    )
    .slice(0, 8);
  const chatResults = needle
    ? chats
        .filter((chat) => (chat.title ?? "New conversation").toLocaleLowerCase().includes(needle))
        .slice(0, 6)
    : [];

  // From three letters: one or two would bring it up for almost anything.
  const findsShortcuts = needle.length > 2 && SHORTCUT_WORDS.includes(needle);

  const switchWorkspace = () => {
    workspaceOpener.remember();
    setNavigationOpen(false);
    setWorkspaceOpen(true);
  };

  const [shortcutsOpen, setShortcutsOpen] = useState(false);
  const shortcutsOpener = useOpener();
  const openShortcuts = () => {
    shortcutsOpener.remember();
    setShortcutsOpen(true);
  };
  const shortcuts = shortcutGroups({
    sections,
    go: navigate,
    search: openSearch,
    switchWorkspace,
    help: openShortcuts,
  });
  const [shortcutsOn] = useShortcutsOn();
  useShortcuts(shortcuts, shortcutsOn);

  return (
    <div className={`lm-shell${isChat ? " lm-shell--chat" : ""}`}>
      <a href="#workspace-content" className="lm-skiplink">
        Skip to content
      </a>
      {!compact && !sidebarCollapsed ? (
        <aside className="lm-sidebar" aria-label="Workspace sidebar">
          <div className="lm-sidebar-brand">
            <Link href={HOME.href} className="lm-brand">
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
          <div className="shrink-0 px-3 pb-3">
            <WorkspaceCard label={workspaceLabel} onClick={switchWorkspace} />
          </div>
          <div className="lm-sidebar-content">
            <div className="lm-sidebar-top">
              <div className="flex items-center gap-2">
                <button
                  type="button"
                  className="lm-navlink lm-sidebar-search min-w-0 flex-1"
                  onClick={openSearch}
                >
                  <Icon name="search" size={18} />
                  <span>Search</span>
                  <kbd>⌘ K</kbd>
                </button>
                <NewMenu>
                  <Button
                    variant="primary"
                    size="icon"
                    className="shrink-0"
                    aria-label="New"
                    title="New"
                  >
                    <Plus aria-hidden="true" />
                  </Button>
                </NewMenu>
              </div>
            </div>
            <nav aria-label="Primary" className="flex flex-none flex-col">
              <div className="lm-sidebar-top">
                <NavLink section={COPILOT} current={place?.section.id === COPILOT.id} />
                <NavLink
                  section={INBOX}
                  current={place?.section.id === INBOX.id}
                  count={inboxCount}
                />
              </div>
              <div className="lm-sidebar-menu">
                <SectionNav sections={sections} place={place} />
              </div>
            </nav>
            <div className="lm-sidebar-foot">
              <NavLink section={SETTINGS} current={place?.section.id === SETTINGS.id} />
            </div>
          </div>
        </aside>
      ) : null}
      <div className="lm-frame">
        <header className="lm-contextbar">
          {back ? (
            <Button
              variant="ghost"
              size="icon"
              aria-label="Back"
              title="Back"
              data-slot="button"
              onClick={() => (backStep ? backStep() : goBack(parentScreen(path, search)))}
            >
              <ArrowLeft aria-hidden="true" />
            </Button>
          ) : null}
          {/* A phone keeps Menu and "+ New" in its bottom bar. */}
          {!compact && sidebarCollapsed ? (
            <>
              <IconButton
                icon="menu"
                variant="ghost"
                aria-label="Open sidebar"
                onClick={() => setSidebarCollapsed(false)}
              />
              <NewMenu>
                <Button variant="primary" size="icon" aria-label="New" title="New">
                  <Plus aria-hidden="true" />
                </Button>
              </NewMenu>
            </>
          ) : null}
          {screenIcon ? <IconChip icon={screenIcon} size="sm" /> : null}
          <div className="lm-appbar-title">
            <div ref={setTitleSlot} className="lm-appbar-slot" />
            {headerClaims.length === 0 ? <span className="lm-context-title">{title}</span> : null}
            {/* An open sidebar has this switch; the room goes to the page's title. */}
            {compact || sidebarCollapsed ? (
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
            ) : null}
          </div>
          <div ref={setActionsSlot} className="lm-appbar-actions" />
          <div className="lm-context-actions">
            {/* On a phone the Copilot tab is the way in; the button appears only
             * when it can carry the open record with it. */}
            {!compact || recordChip.record ? (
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
                {compact ? null : (
                  <kbd aria-hidden="true" className="font-sans text-xs text-text-3">
                    {shortcutHint()}
                  </kbd>
                )}
              </Button>
            ) : null}
            <NotificationsBell />
            {/* On a phone, search is at the top of the Menu. */}
            {compact ? null : (
              <IconButton
                icon="search"
                variant="ghost"
                aria-label="Search pages and chats (Ctrl+K)"
                onClick={openSearch}
              />
            )}
          </div>
        </header>
        <main id="workspace-content" tabIndex={-1} className="lm-main">
          <div key={tenant} className={isChat ? "lm-content lm-content--flush" : "lm-content"}>
            <PageHeaderSlotContext.Provider value={headerSlot}>
              <SuggestedActions path={path} />
              <BackStepContext.Provider value={registerStep}>{children}</BackStepContext.Provider>
            </PageHeaderSlotContext.Provider>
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
      <Toaster />
      {compact ? (
        <MobileTabBar
          active={place?.section.id ?? null}
          count={inboxCount}
          onMenu={() => setNavigationOpen(true)}
        />
      ) : null}
      <Drawer open={compact && navigationOpen} onOpenChange={setNavigationOpen}>
        <DrawerContent
          title="LedgerMind"
          onSwipeClose={closeNavigation}
          className="font-spec"
          header={
            <Link
              href={HOME.href}
              onClick={closeNavigation}
              className="flex items-center gap-2 text-base font-semibold text-text"
            >
              <LogoMark size={24} />
              LedgerMind
            </Link>
          }
        >
          <DrawerMenu
            workspaceLabel={workspaceLabel}
            sections={sections}
            place={place}
            onSwitchWorkspace={switchWorkspace}
            onSearch={openSearch}
            onNavigate={closeNavigation}
          />
        </DrawerContent>
      </Drawer>
      <Dialog open={workspaceOpen} onOpenChange={setWorkspaceOpen}>
        <DialogContent title="Switch workspace" onCloseAutoFocus={workspaceOpener.restore}>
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
            <EmptyState message="No workspaces yet." className="py-3" />
          ) : null}
          {tenants.data?.tenant_mappings.length ? (
            <WorkspacePicker
              mappings={tenants.data.tenant_mappings}
              current={tenant}
              onChoose={(tenantId) => {
                setWorkspaceOpen(false);
                if (tenantId !== activeTenantId()) {
                  selectWorkspace(tenantId);
                  navigate(HOME.href);
                }
              }}
            />
          ) : null}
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
          <DesktopWorkspaces onChoose={() => setWorkspaceOpen(false)} />
        </DialogContent>
      </Dialog>
      <Dialog open={shortcutsOpen} onOpenChange={setShortcutsOpen}>
        <DialogContent
          title="Keyboard shortcuts"
          size="lg"
          onCloseAutoFocus={shortcutsOpener.restore}
        >
          <ShortcutsHelp groups={shortcuts} />
        </DialogContent>
      </Dialog>
      <Dialog open={searchOpen} onOpenChange={setSearchOpen}>
        <DialogContent
          title="Search LedgerMind"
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
            placeholder="Search pages, records and chats"
            aria-label="Search pages, records and chats"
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
            {/* Also the way back to them once they are turned off. */}
            {findsShortcuts ? (
              <ActionRow
                label="Keyboard shortcuts"
                icon="tools"
                onClick={() => {
                  setSearchOpen(false);
                  setShortcutsOpen(true);
                }}
              />
            ) : null}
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
            <RecordResults
              key={tenant}
              query={searchText}
              nothingElse={pageResults.length === 0 && chatResults.length === 0 && !findsShortcuts}
              onChoose={choosePage}
            />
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
