import {
  type CSSProperties,
  type ReactNode,
  type RefObject,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";

import { useQueryClient } from "@tanstack/react-query";
import { AppShell } from "@astryxdesign/core/AppShell";
import { BottomSheet } from "@astryxdesign/core/BottomSheet";
import { Button } from "@astryxdesign/core/Button";
import { Heading } from "@astryxdesign/core/Heading";
import { IconButton } from "@astryxdesign/core/IconButton";
import { Selector } from "@astryxdesign/core/Selector";
import { SideNav, SideNavHeading, SideNavItem, SideNavSection } from "@astryxdesign/core/SideNav";
import { HStack, VStack } from "@astryxdesign/core/Stack";
import { Tab, TabList } from "@astryxdesign/core/TabList";
import { Text } from "@astryxdesign/core/Text";
import { TopNav } from "@astryxdesign/core/TopNav";
import {
  Building2,
  ChartColumn,
  CreditCard,
  Ellipsis,
  Layers,
  LayoutDashboard,
  type LucideIcon,
  RefreshCw,
  ScrollText,
  SlidersHorizontal,
  Sparkles,
  Users,
} from "lucide-react";

import { EmptyBlock } from "@/components/Feedback";
import { PageHeader } from "@/components/PageHeader";
import { AiProvidersPage } from "@/features/ai/AiProvidersPage";
import { AuditPage } from "@/features/audit/AuditPage";
import { OverviewPage } from "@/features/overview/OverviewPage";
import { PlansPage } from "@/features/plans/PlansPage";
import { AiUsagePage } from "@/features/usage/AiUsagePage";
import { SubscriptionsPage } from "@/features/subscriptions/SubscriptionsPage";
import { TenantDetailPage } from "@/features/tenants/TenantDetailPage";
import { TenantsPage } from "@/features/tenants/TenantsPage";
import { UserDetailPage } from "@/features/users/UserDetailPage";
import { UsersPage } from "@/features/users/UsersPage";
import { useBreakpoint } from "@/lib/breakpoint";
import { keys } from "@/lib/queries";
import { SettingsPage } from "@/features/settings/SettingsPage";
import { matchRoute, navigate, useLocation } from "@/lib/router";
import type { ThemeMode } from "@/lib/theme-mode";

interface NavEntry {
  name: string;
  href: string;
  label: string;
  icon: LucideIcon;
}

const NAV: NavEntry[] = [
  { name: "overview", href: "/", label: "Overview", icon: LayoutDashboard },
  { name: "tenants", href: "/tenants", label: "Tenants", icon: Building2 },
  { name: "users", href: "/users", label: "Users", icon: Users },
  { name: "plans", href: "/plans", label: "Plans and prices", icon: Layers },
  { name: "subscriptions", href: "/subscriptions", label: "Subscriptions", icon: CreditCard },
  { name: "ai", href: "/ai-providers", label: "AI providers", icon: Sparkles },
  { name: "ai-usage", href: "/ai-usage", label: "AI usage", icon: ChartColumn },
  { name: "audit", href: "/audit", label: "Audit log", icon: ScrollText },
  { name: "settings", href: "/settings", label: "Settings", icon: SlidersHorizontal },
];

/** Which nav entry owns a route; detail routes belong to their list. */
const NAV_FOR_ROUTE: Record<string, string> = { tenant: "tenants", user: "users" };

/** The phone tab bar groups plans and subscriptions as Billing and tucks the rest under More. */
const TAB_FOR_NAV: Record<string, string> = {
  overview: "overview",
  tenants: "tenants",
  users: "users",
  plans: "billing",
  subscriptions: "billing",
  ai: "more",
  "ai-usage": "more",
  audit: "more",
  settings: "more",
};

const TAB_ORDER = ["overview", "tenants", "users", "billing", "more"];

const THEME_OPTIONS = [
  { value: "system", label: "System" },
  { value: "light", label: "Light" },
  { value: "dark", label: "Dark" },
];

interface ShellProps {
  subject: string;
  themeMode: ThemeMode;
  onThemeModeChange: (mode: ThemeMode) => void;
  onSignOut: () => void;
}

export function Shell(props: ShellProps) {
  const { pathname } = useLocation();
  const layout = useBreakpoint();
  const route = matchRoute(pathname);
  const active = route ? (NAV_FOR_ROUTE[route.name] ?? route.name) : null;

  useEffect(() => {
    const entry = NAV.find((item) => item.name === active);
    document.title = `${entry?.label ?? "Not found"} | LedgerMind admin`;
  }, [active]);

  const routeKey = `${route?.name ?? "missing"}:${route?.params.id ?? ""}`;
  const page = (
    <PageFrame routeKey={routeKey}>
      <Routes name={route?.name ?? null} params={route?.params ?? {}} />
    </PageFrame>
  );

  return layout === "phone" ? (
    <PhoneShell {...props} active={active}>
      {page}
    </PhoneShell>
  ) : (
    <WideShell {...props} active={active} collapsed={layout === "tablet"}>
      {page}
    </WideShell>
  );
}

/** The scrollable ancestor of an element, or the window when the page itself scrolls. */
function scrollParent(element: HTMLElement): HTMLElement | null {
  for (let node = element.parentElement; node; node = node.parentElement) {
    const { overflowY } = getComputedStyle(node);
    if ((overflowY === "auto" || overflowY === "scroll") && node.scrollHeight > node.clientHeight) {
      return node;
    }
  }
  return null;
}

/**
 * One page of the console. A new key remounts it, which plays the entry animation; after a
 * navigation the view returns to the top and keyboard focus moves to the page heading so
 * screen readers announce where they landed.
 */
function PageFrame({ routeKey, children }: { routeKey: string; children: ReactNode }) {
  const ref = useRef<HTMLDivElement>(null);
  const shown = useRef(routeKey);
  useEffect(() => {
    // Only a change of page moves focus, never the first render (or a StrictMode replay).
    if (shown.current === routeKey) return;
    shown.current = routeKey;
    const page = ref.current;
    if (!page) return;
    scrollParent(page)?.scrollTo({ top: 0 });
    window.scrollTo({ top: 0 });
    const heading = page.querySelector("h1");
    if (heading) {
      heading.tabIndex = -1;
      heading.focus({ preventScroll: true });
    }
  }, [routeKey]);
  return (
    <div className="page page-enter" key={routeKey} ref={ref}>
      {children}
    </div>
  );
}

/**
 * Position a sliding indicator on the element that matches `selector` inside `track`.
 * It writes --ind-y and --ind-h on the track; CSS transitions the transform.
 */
function useSlidingIndicator(track: RefObject<HTMLElement | null>, selector: string, key: unknown) {
  useLayoutEffect(() => {
    const element = track.current;
    if (!element) return;
    const place = () => {
      const target = element.querySelector<HTMLElement>(selector);
      if (!target) {
        element.style.setProperty("--ind-o", "0");
        return;
      }
      const box = element.getBoundingClientRect();
      const rect = target.getBoundingClientRect();
      element.style.setProperty("--ind-y", `${rect.top - box.top}px`);
      element.style.setProperty("--ind-h", `${rect.height}px`);
      element.style.setProperty("--ind-o", "1");
    };
    place();
    const observer = new ResizeObserver(place);
    observer.observe(element);
    return () => observer.disconnect();
  }, [track, selector, key]);
}

interface WideShellProps extends ShellProps {
  active: string | null;
  collapsed: boolean;
  children: ReactNode;
}

/** Tablet: a collapsed icon rail. Desktop: the full sidebar. */
function WideShell({
  active,
  collapsed,
  children,
  subject,
  themeMode,
  onThemeModeChange,
  onSignOut,
}: WideShellProps) {
  const track = useRef<HTMLDivElement>(null);
  useSlidingIndicator(track, '[aria-current="page"]', `${active}:${collapsed}`);
  return (
    <AppShell
      contentPadding={collapsed ? 6 : 8}
      mobileNav={false}
      sideNav={
        <SideNav
          key={collapsed ? "rail" : "full"}
          header={
            <SideNavHeading heading="LedgerMind" subheading="Admin console" headingHref="/" />
          }
          aria-label="Admin sections"
          collapsible={collapsed ? { defaultIsCollapsed: true } : false}
          footer={
            collapsed ? undefined : (
              <Selector
                label="Theme"
                variant="secondary"
                value={themeMode}
                onChange={(value) => onThemeModeChange(value as ThemeMode)}
                options={THEME_OPTIONS}
              />
            )
          }
        >
          <div className="nav-track" ref={track}>
            <span className="nav-indicator" aria-hidden="true" />
            <SideNavSection title="Sections" isHeaderHidden>
              {NAV.map((item) => (
                <SideNavItem
                  key={item.name}
                  label={item.label}
                  icon={item.icon}
                  href={item.href}
                  isSelected={item.name === active}
                />
              ))}
            </SideNavSection>
          </div>
        </SideNav>
      }
      topNav={
        <TopNav
          label="Account"
          endContent={
            <HStack gap={2} vAlign="center" className="topbar-end">
              {collapsed ? (
                <Selector
                  label="Theme"
                  isLabelHidden
                  variant="ghost"
                  value={themeMode}
                  onChange={(value) => onThemeModeChange(value as ThemeMode)}
                  options={THEME_OPTIONS}
                />
              ) : null}
              <span className="topbar-subject" title={subject}>
                <Text type="supporting" aria-label="Signed in as">
                  {subject}
                </Text>
              </span>
              <Button label="Sign out" variant="ghost" onClick={onSignOut} />
            </HStack>
          }
        />
      }
    >
      {children}
    </AppShell>
  );
}

interface PhoneShellProps extends ShellProps {
  active: string | null;
  children: ReactNode;
}

/** Phone: compact top bar, bottom tab bar, and a More sheet for the rest. */
function PhoneShell({
  active,
  children,
  subject,
  themeMode,
  onThemeModeChange,
  onSignOut,
}: PhoneShellProps) {
  const client = useQueryClient();
  const [moreOpen, setMoreOpen] = useState(false);
  const tab = active ? (TAB_FOR_NAV[active] ?? "overview") : "overview";

  return (
    <AppShell
      contentPadding={0}
      mobileNav={false}
      topNav={
        <TopNav
          label="LedgerMind admin"
          heading={
            <Text weight="semibold" size="lg">
              LedgerMind
            </Text>
          }
          endContent={
            <IconButton
              label="Refresh data"
              variant="ghost"
              size="lg"
              icon={<RefreshCw aria-hidden="true" />}
              onClick={() => void client.invalidateQueries({ queryKey: keys.all })}
            />
          }
        />
      }
    >
      {children}
      <nav className="bottom-nav" aria-label="Primary">
        <span
          className="tab-indicator"
          aria-hidden="true"
          style={{ "--tab-index": TAB_ORDER.indexOf(moreOpen ? "more" : tab) } as CSSProperties}
        />
        <TabList
          value={moreOpen ? "more" : tab}
          size="lg"
          overflow="visible"
          onChange={(value) => {
            if (value === "more") setMoreOpen(true);
            else
              navigate(
                value === "overview" ? "/" : value === "billing" ? "/subscriptions" : `/${value}`,
              );
          }}
        >
          <Tab
            value="overview"
            label="Overview"
            icon={<LayoutDashboard aria-hidden="true" />}
            href="/"
          />
          <Tab
            value="tenants"
            label="Tenants"
            icon={<Building2 aria-hidden="true" />}
            href="/tenants"
          />
          <Tab value="users" label="Users" icon={<Users aria-hidden="true" />} href="/users" />
          <Tab
            value="billing"
            label="Billing"
            icon={<CreditCard aria-hidden="true" />}
            href="/subscriptions"
          />
          <Tab value="more" label="More" icon={<Ellipsis aria-hidden="true" />} />
        </TabList>
      </nav>
      {/* Always mounted so the sheet can play its exit animation and return focus. */}
      <BottomSheet
        isOpen={moreOpen}
        onOpenChange={setMoreOpen}
        label="More"
        purpose="info"
        height="hug"
      >
        <div className="sheet-body">
          <Heading level={2}>More</Heading>
          <VStack gap={2} className="sheet-content">
            {NAV.filter((item) => TAB_FOR_NAV[item.name] === "more").map((item) => (
              <Button
                key={item.name}
                label={item.label}
                variant={item.name === active ? "secondary" : "ghost"}
                size="lg"
                width="100%"
                href={item.href}
                icon={<item.icon aria-hidden="true" />}
                onClick={() => setMoreOpen(false)}
              />
            ))}
            <Selector
              label="Theme"
              value={themeMode}
              presentation="adaptive"
              size="lg"
              onChange={(value) => onThemeModeChange(value as ThemeMode)}
              options={THEME_OPTIONS}
            />
          </VStack>
          <div className="sheet-footer">
            <VStack gap={2}>
              <Text type="supporting" maxLines={1}>
                Signed in as {subject}
              </Text>
              <Button
                label="Sign out"
                variant="secondary"
                size="lg"
                width="100%"
                onClick={onSignOut}
              />
            </VStack>
          </div>
        </div>
      </BottomSheet>
    </AppShell>
  );
}

function Routes({
  name,
  params,
}: {
  name: string | null;
  params: Record<string, string>;
}): ReactNode {
  switch (name) {
    case "overview":
      return <OverviewPage />;
    case "tenants":
      return <TenantsPage />;
    case "tenant":
      return <TenantDetailPage id={params.id ?? ""} key={params.id} />;
    case "users":
      return <UsersPage />;
    case "user":
      return <UserDetailPage id={params.id ?? ""} key={params.id} />;
    case "plans":
      return <PlansPage />;
    case "subscriptions":
      return <SubscriptionsPage />;
    case "ai":
      return <AiProvidersPage />;
    case "ai-usage":
      return <AiUsagePage />;
    case "audit":
      return <AuditPage />;
    case "settings":
      return <SettingsPage />;
    default:
      return (
        <>
          <PageHeader title="Page not found" />
          <EmptyBlock
            title="This page does not exist."
            action={<Button label="Go to overview" variant="secondary" href="/" />}
          />
        </>
      );
  }
}
