import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

import {
  beginSignIn,
  authConfigured,
  bootstrapLocalSession,
  beginCloudConnect,
  completeCloudConnect,
  consumeAuthIntent,
  disconnectCloud,
  exchangeCallback,
  localStatus,
  readAccessToken,
  signOut,
  consumeCallback,
  type LocalStatus,
} from "./lib/auth";
import {
  activeTenantId,
  activeWorkspace,
  clearWorkspace,
  onWorkspaceChange,
  selectWorkspace,
} from "./lib/active-workspace";
import {
  invalidateLedgerWrites,
  invalidateMediaWrites,
  invalidateTaxWrites,
  stale,
  workspaceKeys,
} from "./lib/query";
import { Link, navigate, usePathname } from "./lib/router";
import { isLocalRuntime, runtimeConfig } from "./lib/runtime-config";
import { Badge, Button, ResponsiveModal, Stat } from "./components/primitives";
import { ContactsPage } from "./components/contacts-page";
import { Copilot } from "./components/copilot";
import {
  accountingApi,
  scaledMoney,
  type Account,
  type MediaObject,
  type Suggestion,
  type TaxPack,
  type TaxRegistration,
  type TenantMapping,
  type TaxResolveSuggestion,
} from "./lib/accounting-api";

const navGroups = [
  {
    label: "Workspace",
    items: [
      { label: "Overview", href: "/app/overview", icon: "⌂" },
      { label: "Inbox", href: "/app/inbox", icon: "◌" },
      { label: "Messages", href: "/app/messages", icon: "✉" },
    ],
  },
  {
    label: "Money in",
    items: [
      { label: "Sales", href: "/app/sales/invoices", icon: "↗" },
      { label: "Customers", href: "/app/sales/customers", icon: "◎" },
    ],
  },
  {
    label: "Money out",
    items: [
      { label: "Purchases", href: "/app/purchases/bills", icon: "↘" },
      { label: "Vendors", href: "/app/purchases/vendors", icon: "◍" },
    ],
  },
  {
    label: "Control",
    items: [
      { label: "Banking", href: "/app/banking", icon: "▣" },
      { label: "Accounting", href: "/app/accounting/accounts", icon: "≡" },
      { label: "Inventory", href: "/app/inventory", icon: "□" },
      { label: "Reports", href: "/app/reports", icon: "▥" },
      { label: "Documents", href: "/app/documents", icon: "▤" },
      { label: "Automations", href: "/app/automations", icon: "⌁" },
    ],
  },
];

function NavIcon({ name }: { name: string }): React.JSX.Element {
  const paths: Record<string, string> = {
    "⌂": "M3 11.5 12 4l9 7.5V21h-6v-6H9v6H3z",
    "◌": "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18Zm0 5v4l3 2",
    "✉": "M3 6h18v12H3zM3 7l9 6 9-6",
    "↗": "M5 19 19 5M9 5h10v10",
    "◎": "M12 12a4 4 0 1 0 0-8 4 4 0 0 0 0 8Zm-8 8c1.8-3 4.5-4.5 8-4.5s6.2 1.5 8 4.5",
    "↘": "M5 5l14 14M9 19h10V9",
    "◍": "M4 5h16v14H4zM8 9h8M8 13h6",
    "▣": "M4 4h16v16H4zM8 8h8M8 12h8M8 16h5",
    "≡": "M5 6h14M5 12h14M5 18h14",
    "□": "M5 5h14v14H5zM9 9h6v6H9z",
    "▥": "M4 4h16v16H4zM8 16v-4m4 4V7m4 9v-6",
    "▤": "M6 3h9l4 4v14H6zM15 3v5h4M9 12h6m-6 4h6",
    "⌁": "M4 14c2-5 5-5 8 0s6 5 8 0M4 10c2-5 5-5 8 0s6 5 8 0",
    "✦": "m12 3 1.7 5.3L19 10l-5.3 1.7L12 17l-1.7-5.3L5 10l5.3-1.7z",
    "⚙": "M12 8a4 4 0 1 0 0 8 4 4 0 0 0 0-8Zm0-5v3m0 12v3m9-9h-3M6 12H3m15.4-6.4-2.1 2.1M7.7 16.3l-2.1 2.1m12.8 0-2.1-2.1M7.7 7.7 5.6 5.6",
  };
  return (
    <svg className="nav-icon" viewBox="0 0 24 24" aria-hidden="true">
      <path d={paths[name] ?? paths["□"]} />
    </svg>
  );
}

function isActive(path: string, href: string): boolean {
  return path === href || path.startsWith(`${href}/`);
}

const DAY_MS = 86_400_000;

function todayLabel(): string {
  return new Date().toLocaleDateString("en-US", {
    weekday: "long",
    month: "long",
    day: "numeric",
  });
}

function shortDate(iso: string | undefined): string {
  if (!iso) return "—";
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso;
  return date.toLocaleDateString("en-US", { month: "short", day: "numeric" });
}

function daypart(): string {
  const hour = new Date().getHours();
  return hour < 12 ? "morning" : hour < 17 ? "afternoon" : "evening";
}

function breadcrumbFor(path: string): [string, string] {
  if (path === "/app/settings") return ["Workspace", "Settings"];
  const match = navGroups
    .flatMap((group) => group.items.map((item) => ({ group: group.label, ...item })))
    .filter((item) => isActive(path, item.href))
    .sort((a, b) => b.href.length - a.href.length)[0];
  if (match) return [match.group, match.label];
  return ["Workspace", "Overview"];
}

/** The currently-active tenant id, re-rendered on every workspace switch so
 * tenant-scoped query keys always point at the live workspace. */
function useActiveTenant(): string {
  const [tenant, setTenant] = useState(() => activeTenantId() ?? "default");
  useEffect(() => onWorkspaceChange(() => setTenant(activeTenantId() ?? "default")), []);
  return tenant;
}

function queryError(error: unknown): string {
  return error instanceof Error ? error.message : "Could not load live data.";
}

function ThemeToggle(): React.JSX.Element {
  const [theme, setTheme] = useState(() => localStorage.getItem("ledgermind.theme") ?? "system");
  const cycle = () => {
    const next = theme === "light" ? "dark" : theme === "dark" ? "system" : "light";
    setTheme(next);
    localStorage.setItem("ledgermind.theme", next);
    const dark =
      next === "dark" ||
      (next === "system" && window.matchMedia("(prefers-color-scheme: dark)").matches);
    document.documentElement.dataset.theme = dark ? "dark" : "light";
  };
  return (
    <button className="icon-button" onClick={cycle} aria-label={`Theme: ${theme}. Change theme`}>
      {theme === "dark" ? "☾" : theme === "light" ? "☀" : "◐"}
    </button>
  );
}

function SignInGate(): React.JSX.Element {
  const start = () => {
    sessionStorage.setItem("ledgermind.after_sign_in", window.location.pathname);
    void beginSignIn();
  };
  if (isLocalRuntime()) {
    // Local mode: the loopback session token is minted at bootstrap; landing
    // here means that mint failed. Retry re-asks the embedded runtime.
    return (
      <main className="auth-page">
        <div className="auth-card">
          <div className="brand-mark">L</div>
          <span className="eyebrow">LedgerMind Local</span>
          <h1>Local session unavailable.</h1>
          <p>
            The embedded runtime did not issue a session. This usually means it is still starting.
          </p>
          <Button
            onClick={() => {
              void bootstrapLocalSession()
                .then(() => window.location.reload())
                .catch(() => undefined);
            }}
          >
            Retry connection
          </Button>
        </div>
      </main>
    );
  }
  return (
    <main className="auth-page">
      <div className="auth-card">
        <div className="brand-mark">L</div>
        <span className="eyebrow">LedgerMind</span>
        <h1>Accounting that keeps its calm.</h1>
        <p>Your workspace is ready when you are. Sign in to continue to the books.</p>
        {authConfigured() ? (
          <Button onClick={start}>Sign in securely</Button>
        ) : (
          <div className="notice">
            <strong>Local auth is not configured.</strong>
            <span>
              Set VITE_AUTH_ISSUER_URL, VITE_AUTH_CLIENT_ID, and VITE_AUTH_AUDIENCE to connect your
              identity provider.
            </span>
          </div>
        )}
        <Link href="/" className="text-link">
          Back to product overview
        </Link>
      </div>
    </main>
  );
}

// Module-level claim: React StrictMode mounts the callback effect twice, and
// the second pass must not re-run the exchange — it would consume the
// (already-removed) cloud intent and store the issuer token as the local
// bearer. The claim survives effect re-runs for the page's lifetime, which is
// fine because the callback URL is single-use.
let authCallbackClaimed = false;

function AuthCallback(): React.JSX.Element {
  const [message, setMessage] = useState("Finishing your secure sign-in…");
  useEffect(() => {
    let cancelled = false;
    const finish = async () => {
      if (authCallbackClaimed) return;
      authCallbackClaimed = true;
      const callback = consumeCallback();
      if (!callback) {
        setMessage("This sign-in link is incomplete or expired.");
        return;
      }
      const intent = consumeAuthIntent();
      try {
        if (intent === "cloud") {
          await completeCloudConnect(callback.code, callback.verifier);
          if (!cancelled) navigate("/app/settings");
          return;
        }
        await exchangeCallback(callback.code, callback.verifier);
        if (!cancelled)
          navigate(sessionStorage.getItem("ledgermind.after_sign_in") ?? "/app/onboarding");
      } catch (error) {
        if (!cancelled)
          setMessage(error instanceof Error ? error.message : "Sign-in could not be completed.");
      }
    };
    void finish();
    return () => {
      cancelled = true;
    };
  }, []);
  return (
    <main className="auth-page">
      <div className="auth-card callback-card">
        <div className="brand-mark">L</div>
        <span className="eyebrow">LedgerMind</span>
        <h1>One moment.</h1>
        <p>{message}</p>
        {message.includes("could not") || message.includes("incomplete") ? (
          <Button variant="outline" onClick={() => navigate("/app/onboarding")}>
            Try again
          </Button>
        ) : (
          <span className="loading-line" aria-label="Loading" />
        )}
      </div>
    </main>
  );
}

async function apiRequest<T>(path: string, init: RequestInit = {}): Promise<T> {
  const token = readAccessToken();
  const headers = new Headers(init.headers);
  headers.set("content-type", "application/json");
  if (token) headers.set("authorization", `Bearer ${token}`);
  const response = await fetch(`${runtimeConfig().apiBaseUrl}${path}`, { ...init, headers });
  if (!response.ok) {
    const body = (await response.json().catch(() => ({}))) as { error?: { message?: string } };
    throw new Error(body.error?.message ?? `Request failed (${response.status})`);
  }
  return response.json() as Promise<T>;
}

function Redirect({ to }: { to: string }): null {
  useEffect(() => {
    navigate(to);
  }, [to]);
  return null;
}

function Onboarding(): React.JSX.Element {
  const [name, setName] = useState("");
  const [country, setCountry] = useState("IN");
  const [currency, setCurrency] = useState("INR");
  const [businessType, setBusinessType] = useState<"service" | "retail">("service");
  const [state, setState] = useState<"idle" | "saving" | "error">("idle");
  const [error, setError] = useState("");
  const submit = async (event: React.FormEvent) => {
    event.preventDefault();
    setState("saving");
    setError("");
    try {
      await apiRequest("/auth/workspaces", {
        method: "POST",
        headers: { "idempotency-key": crypto.randomUUID() },
        body: JSON.stringify({
          name,
          preferences: {
            base_currency: currency,
            country,
            fiscal_year_start_month: 1,
            business_type: businessType,
          },
        }),
      });
      navigate("/app/overview");
    } catch (requestError) {
      setState("error");
      setError(
        requestError instanceof Error ? requestError.message : "Workspace could not be created.",
      );
    }
  };
  return (
    <main className="onboarding-page">
      <div className="onboarding-progress">
        <span className="brand-mark small">L</span>
        <span>Workspace setup</span>
        <span className="progress-step">
          01 <i /> 02 <i /> 03
        </span>
      </div>
      <form className="onboarding-card" onSubmit={submit}>
        <span className="eyebrow">Start with the right defaults</span>
        <h1>Tell us about the business.</h1>
        <p>We’ll create a clean chart of accounts and keep these choices editable as you grow.</p>
        <label className="form-field">
          <span>Business or workspace name</span>
          <input
            required
            value={name}
            onChange={(event) => setName(event.target.value)}
            placeholder="Acme Studio"
            autoFocus
          />
        </label>
        <div className="form-grid">
          <label className="form-field">
            <span>Country</span>
            <select value={country} onChange={(event) => setCountry(event.target.value)}>
              <option value="IN">India</option>
              <option value="US">United States</option>
              <option value="GB">United Kingdom</option>
              <option value="AU">Australia</option>
            </select>
          </label>
          <label className="form-field">
            <span>Base currency</span>
            <select value={currency} onChange={(event) => setCurrency(event.target.value)}>
              <option value="INR">INR · Indian rupee</option>
              <option value="USD">USD · US dollar</option>
              <option value="EUR">EUR · Euro</option>
              <option value="GBP">GBP · Pound sterling</option>
            </select>
          </label>
        </div>
        <fieldset className="choice-field">
          <legend>What do you sell?</legend>
          <div className="choice-grid">
            <label className={businessType === "service" ? "selected" : ""}>
              <input
                type="radio"
                name="business-type"
                checked={businessType === "service"}
                onChange={() => setBusinessType("service")}
              />
              <strong>Services</strong>
              <small>Projects, retainers, consulting</small>
            </label>
            <label className={businessType === "retail" ? "selected" : ""}>
              <input
                type="radio"
                name="business-type"
                checked={businessType === "retail"}
                onChange={() => setBusinessType("retail")}
              />
              <strong>Products</strong>
              <small>Stock, sales, and inventory</small>
            </label>
          </div>
        </fieldset>
        {state === "error" && (
          <div className="notice" role="alert">
            {error}
          </div>
        )}
        <Button type="submit" disabled={state === "saving"}>
          {state === "saving" ? "Creating workspace…" : "Create workspace →"}
        </Button>
        <span className="form-footnote">You can invite your team after setup.</span>
      </form>
    </main>
  );
}

function Sidebar({ path, onCopilot }: { path: string; onCopilot: () => void }): React.JSX.Element {
  // The membership list lives in the shared query cache — the same
  // ["lm","tenants"] entry Overview/Settings read, fetched once.
  const tenantsQuery = useQuery({
    queryKey: workspaceKeys.tenants(),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => accountingApi.tenants({ signal }),
  });
  const tenants: TenantMapping[] = tenantsQuery.data?.tenant_mappings ?? [];
  // Label is LIVE — resolved per workspace epoch, never from the cached
  // tenants payload (a snapshot that would go stale across switches).
  const workspace = useSyncExternalStore(onWorkspaceChange, activeWorkspace);
  const workspaceLabel = workspace?.label ?? tenants[0]?.label ?? tenants[0]?.name;
  const tenantLabel = workspaceLabel ?? (isLocalRuntime() ? "Local workspace" : "Workspace");
  // Which sidebar popover is open — workspace switcher or the account menu.
  const [menu, setMenu] = useState<"workspace" | "account" | null>(null);
  const sidebarRef = useRef<HTMLElement | null>(null);
  useEffect(() => {
    if (!menu) return;
    const onPointerDown = (event: PointerEvent) => {
      if (sidebarRef.current && !sidebarRef.current.contains(event.target as Node)) setMenu(null);
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") setMenu(null);
    };
    document.addEventListener("pointerdown", onPointerDown);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      document.removeEventListener("keydown", onKey);
    };
  }, [menu]);
  // An explicit switch (persisted + aborts in-flight requests); the cache
  // wipe + label resolution ride the workspace-change listener, so the row
  // only has to call selectWorkspace.
  const chooseWorkspace = (tenantId: string) => {
    setMenu(null);
    if (tenantId !== activeTenantId()) selectWorkspace(tenantId);
  };
  const currentTenantId = activeTenantId();
  return (
    <aside className="sidebar" ref={sidebarRef}>
      <div className="brand">
        <span className="brand-mark small">L</span>
        <span className="brand-word">LedgerMind</span>
      </div>
      <div className="sidebar-popover-wrap">
        <button
          className="workspace-switcher"
          onClick={() => setMenu(menu === "workspace" ? null : "workspace")}
          title="Switch workspace"
          aria-expanded={menu === "workspace"}
        >
          <span className="workspace-avatar">{tenantLabel.slice(0, 1).toUpperCase()}</span>
          <span>
            <strong>{tenantLabel}</strong>
            <small>{isLocalRuntime() ? "Local · works offline" : "Active workspace"}</small>
          </span>
          <span className="chevron">⌄</span>
        </button>
        {menu === "workspace" && (
          <div className="sidebar-popover below" role="menu" aria-label="Workspaces">
            {tenants.length === 0 && <button disabled>Loading workspaces…</button>}
            {tenants.map((mapping) => {
              const label = mapping.label ?? mapping.name ?? mapping.tenant_id;
              const current = mapping.tenant_id === currentTenantId;
              return (
                <button
                  key={mapping.tenant_id}
                  role="menuitem"
                  onClick={() => chooseWorkspace(mapping.tenant_id)}
                >
                  <span className="workspace-avatar popover-avatar">
                    {label.slice(0, 1).toUpperCase()}
                  </span>
                  <span className="popover-label">
                    <strong>{label}</strong>
                    {current && <Badge tone="positive">Current</Badge>}
                  </span>
                </button>
              );
            })}
          </div>
        )}
      </div>
      <nav>
        {navGroups.map((group) => (
          <div className="nav-group" key={group.label}>
            <span className="nav-label">{group.label}</span>
            {group.items.map((item) => (
              <Link
                key={item.href}
                href={item.href}
                className={`nav-link ${isActive(path, item.href) ? "active" : ""}`}
              >
                <NavIcon name={item.icon} />
                <span>{item.label}</span>
              </Link>
            ))}
          </div>
        ))}
        <button className="nav-link copilot-nav" onClick={onCopilot}>
          <NavIcon name="✦" />
          <span>Copilot</span>
          <Badge tone="positive">New</Badge>
        </button>
      </nav>
      <div className="sidebar-bottom">
        <Link
          href="/app/settings"
          className={`nav-link ${isActive(path, "/app/settings") ? "active" : ""}`}
        >
          <NavIcon name="⚙" />
          <span>Settings</span>
        </Link>
        <div className="sidebar-popover-wrap">
          <button
            className="user-row"
            onClick={() => setMenu(menu === "account" ? null : "account")}
            aria-expanded={menu === "account"}
            aria-label="Account menu"
          >
            <span className="user-avatar">{tenantLabel.slice(0, 1).toUpperCase()}</span>
            <span>
              <strong>{isLocalRuntime() ? "Local user" : tenantLabel}</strong>
              <small>{isLocalRuntime() ? "This device" : "Signed in"}</small>
            </span>
            <span className="chevron">⋯</span>
          </button>
          {menu === "account" && (
            <div className="sidebar-popover above" role="menu" aria-label="Account">
              <button
                role="menuitem"
                onClick={() => {
                  setMenu(null);
                  navigate("/app/settings");
                }}
              >
                Workspace settings
              </button>
              <button
                role="menuitem"
                // Local mode has no external identity — the session token is
                // re-minted on every launch, so signing out is a no-op.
                disabled={isLocalRuntime()}
                onClick={() => {
                  setMenu(null);
                  signOut();
                  clearWorkspace();
                  navigate("/");
                }}
              >
                Sign out
              </button>
            </div>
          )}
        </div>
      </div>
    </aside>
  );
}

function TopBar({
  path,
  onCopilot,
  onSearch,
}: {
  path: string;
  onCopilot: () => void;
  onSearch: () => void;
}): React.JSX.Element {
  const [section, label] = breadcrumbFor(path);
  return (
    <header className="topbar">
      <div className="mobile-brand">
        <span className="brand-mark small">L</span>
        <strong>LedgerMind</strong>
      </div>
      <div className="breadcrumbs">
        <span>{section}</span>
        <span>/</span>
        <strong>{label}</strong>
      </div>
      <div className="top-actions">
        <button className="command-trigger" onClick={onSearch}>
          <span>⌕</span>
          <span>Search anything</span>
          <kbd>⌘ K</kbd>
        </button>
        <ThemeToggle />
        <button className="copilot-trigger" onClick={onCopilot}>
          ✦ <span>Ask Copilot</span>
        </button>
        <button className="notification" aria-label="Notifications">
          ♢<i />
        </button>
      </div>
    </header>
  );
}

function MobileNav({
  path,
  onCopilot,
}: {
  path: string;
  onCopilot: () => void;
}): React.JSX.Element {
  return (
    <nav className="mobile-nav">
      <Link href="/app/overview" className={isActive(path, "/app/overview") ? "active" : ""}>
        <span>⌂</span>Home
      </Link>
      <Link href="/app/sales/invoices" className={isActive(path, "/app/sales") ? "active" : ""}>
        <span>↗</span>Sales
      </Link>
      <Link href="/app/banking" className={isActive(path, "/app/banking") ? "active" : ""}>
        <span>▣</span>Banking
      </Link>
      <button onClick={onCopilot} className="mobile-copilot">
        <span>✦</span>Copilot
      </button>
      <Link href="/app/settings" className={isActive(path, "/app/settings") ? "active" : ""}>
        <span>☰</span>More
      </Link>
    </nav>
  );
}

interface ActivityItem {
  id: string;
  title: string;
  detail: string;
  account: string;
  amount: string;
}

interface OverviewData {
  tenantLabel: string;
  totalAssets: string;
  receivables: string;
  receivableCount: number;
  payables: string;
  payableCount: number;
  netIncome: string;
  chart: bigint[];
  moneyIn: string;
  moneyOut: string;
  activity: ActivityItem[];
  suggestions: Suggestion[];
}

const nameMatches = (account: Account, ...keywords: string[]): boolean =>
  keywords.some((keyword) => account.account_name.toLowerCase().includes(keyword));

function Overview({ onCopilot }: { onCopilot: () => void }): React.JSX.Element {
  const tenant = useActiveTenant();
  // Three tenant-scoped queries — deduped + cached + aborted by the manager.
  const overview = useQuery({
    queryKey: workspaceKeys.overview(tenant),
    staleTime: stale.overview,
    queryFn: ({ signal }) => accountingApi.overview({ signal }),
  });
  const suggestions = useQuery({
    queryKey: workspaceKeys.suggestions(tenant),
    staleTime: stale.feed,
    queryFn: ({ signal }) => accountingApi.pendingSuggestions(50, { signal }),
  });
  const tenants = useQuery({
    queryKey: workspaceKeys.tenants(),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => accountingApi.tenants({ signal }),
  });
  const loading = overview.isLoading || suggestions.isLoading;
  const error =
    (overview.error && queryError(overview.error)) ||
    (suggestions.error && queryError(suggestions.error)) ||
    "";
  const tenantLabel =
    useSyncExternalStore(onWorkspaceChange, activeWorkspace)?.label ??
    tenants.data?.tenant_mappings[0]?.label ??
    tenants.data?.tenant_mappings[0]?.name ??
    (isLocalRuntime() ? "Local workspace" : "Workspace");
  const data: OverviewData | null = overview.data
    ? {
        tenantLabel,
        totalAssets: overview.data.total_assets,
        receivables: overview.data.receivables,
        receivableCount: overview.data.receivable_count,
        payables: overview.data.payables,
        payableCount: overview.data.payable_count,
        netIncome: overview.data.net_income,
        chart: overview.data.chart.map((cell) => scaledMoney(cell)),
        moneyIn: overview.data.money_in,
        moneyOut: overview.data.money_out,
        activity: overview.data.activity.map((line) => ({
          id: line.id,
          title: line.description || "Journal entry",
          detail: shortDate(line.posted_at),
          account: line.account_name,
          amount: line.debit_amount !== "0.0000" ? line.debit_amount : line.credit_amount,
        })),
        suggestions: suggestions.data ?? [],
      }
    : null;
  const chartMax = data?.chart.reduce((max, value) => (value > max ? value : max), 0n) ?? 0n;
  const axisStart = new Date(Date.now() - 29 * DAY_MS);
  const axisMid = new Date(Date.now() - 14 * DAY_MS);
  return (
    <div className="page">
      <div className="page-heading">
        <div>
          <span className="eyebrow">{todayLabel()}</span>
          <h1>Good {daypart()}</h1>
          <p>Here’s the financial pulse for {data?.tenantLabel ?? "your workspace"}.</p>
        </div>
        <div className="heading-actions">
          <Button variant="outline" onClick={onCopilot}>
            ✦ Ask Copilot
          </Button>
        </div>
      </div>
      <section className="stats-grid">
        <Stat
          label="Total assets"
          value={data?.totalAssets ?? "—"}
          detail="Balance sheet"
          tone="positive"
        />
        <Stat
          label="Receivables"
          value={data?.receivables ?? "—"}
          detail={`${data?.receivableCount ?? 0} accounts`}
        />
        <Stat
          label="Payables"
          value={data?.payables ?? "—"}
          detail={`${data?.payableCount ?? 0} accounts`}
          tone="warning"
        />
        <Stat
          label="Net income"
          value={data?.netIncome ?? "—"}
          detail="Income statement"
          tone="positive"
        />
      </section>
      <div className="overview-grid">
        <section className="panel attention-panel">
          <div className="panel-heading">
            <div>
              <span className="eyebrow">Needs attention</span>
              <h2>Keep the books moving</h2>
            </div>
            <Link href="/app/inbox" className="text-link">
              View all
            </Link>
          </div>
          <div className="attention-list">
            {loading ? (
              <div className="empty-state compact">
                <span>Loading live data…</span>
              </div>
            ) : error ? (
              <div className="empty-state compact">
                <strong>Live data unavailable</strong>
                <span>{error}</span>
              </div>
            ) : data && data.suggestions.length === 0 ? (
              <div className="empty-state compact">
                <strong>All caught up</strong>
                <span>Copilot proposals and review items land here when they exist.</span>
              </div>
            ) : (
              data?.suggestions
                .slice(0, 5)
                .map((suggestion, index) => (
                  <Attention
                    key={suggestion.id ?? index}
                    icon="✦"
                    title={`${suggestion.suggestion_type.replaceAll("_", " ")} suggestion`}
                    detail={suggestion.proposed_amount ?? suggestion.status}
                    action="Open inbox"
                    href="/app/inbox"
                  />
                ))
            )}
          </div>
        </section>
        <section className="panel cash-panel">
          <div className="panel-heading">
            <div>
              <span className="eyebrow">Cash movement</span>
              <h2>Last 30 days</h2>
            </div>
          </div>
          {chartMax === 0n ? (
            <div className="empty-state compact">
              <span>No postings in the last 30 days.</span>
            </div>
          ) : (
            <div className="chart">
              <div className="chart-line">
                {data?.chart.map((value, index) => (
                  <span
                    key={index}
                    style={{
                      height: `${Math.max(4, Number((value * 100n) / chartMax))}%`,
                    }}
                  />
                ))}
              </div>
              <div className="chart-axis">
                <span>{shortDate(axisStart.toISOString())}</span>
                <span>{shortDate(axisMid.toISOString())}</span>
                <span>{shortDate(new Date().toISOString())}</span>
              </div>
            </div>
          )}
          <div className="chart-legend">
            <span>
              <i className="dot incoming" />
              Posted debits <strong>{data?.moneyIn ?? "—"}</strong>
            </span>
            <span>
              <i className="dot outgoing" />
              Posted credits <strong>{data?.moneyOut ?? "—"}</strong>
            </span>
          </div>
        </section>
      </div>
      <section className="panel activity-panel">
        <div className="panel-heading">
          <div>
            <span className="eyebrow">Recent activity</span>
            <h2>What changed</h2>
          </div>
          <Link href="/app/accounting/accounts" className="text-link">
            Open ledger
          </Link>
        </div>
        <div className="activity-table">
          <div className="activity-row header">
            <span>Activity</span>
            <span>Account</span>
            <span>Amount</span>
            <span>Status</span>
          </div>
          {data?.activity.length === 0 ? (
            <div className="empty-state compact">
              <span>No journal postings yet — post your first entry to see it here.</span>
            </div>
          ) : (
            data?.activity.map((item) => (
              <Activity
                key={item.id}
                title={item.title}
                detail={item.detail}
                account={item.account}
                amount={item.amount}
                status="Posted"
              />
            ))
          )}
        </div>
      </section>
    </div>
  );
}

function Attention({
  icon,
  title,
  detail,
  action,
  href,
  tone = "neutral",
}: {
  icon: string;
  title: string;
  detail: string;
  action: string;
  href: string;
  tone?: "neutral" | "warning" | "danger";
}): React.JSX.Element {
  return (
    <div className="attention-row">
      <span className={`attention-icon ${tone}`}>{icon}</span>
      <div>
        <strong>{title}</strong>
        <span>{detail}</span>
      </div>
      <Link href={href}>
        {action} <span>→</span>
      </Link>
    </div>
  );
}
function Activity({
  title,
  detail,
  account,
  amount,
  status,
  warning,
}: {
  title: string;
  detail: string;
  account: string;
  amount: string;
  status: string;
  warning?: boolean;
}): React.JSX.Element {
  return (
    <div className="activity-row">
      <div>
        <strong>{title}</strong>
        <span>{detail}</span>
      </div>
      <span>{account}</span>
      <strong className={amount.startsWith("+") ? "positive-text" : "money"}>{amount}</strong>
      <Badge tone={warning ? "warning" : "positive"}>{status}</Badge>
    </div>
  );
}

function LiveAccountsPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const queryClient = useQueryClient();
  const {
    data,
    error,
    isLoading: loading,
  } = useQuery({
    queryKey: workspaceKeys.accounts(tenant),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => accountingApi.accounts({ signal }),
  });
  const reload = () =>
    void queryClient.invalidateQueries({ queryKey: workspaceKeys.accounts(tenant) });
  const [newAccountOpen, setNewAccountOpen] = useState(false);
  const [entryOpen, setEntryOpen] = useState(false);
  const accounts = data?.accounts ?? [];
  return (
    <div className="page">
      <div className="page-heading">
        <div>
          <span className="eyebrow">Control · Accounting</span>
          <h1>Chart of accounts</h1>
          <p>Live balances from your ledger.</p>
        </div>
        <div className="heading-actions">
          <Button variant="outline" onClick={() => setNewAccountOpen(true)}>
            ＋ New account
          </Button>
          <Button onClick={() => setEntryOpen(true)}>＋ Journal entry</Button>
        </div>
      </div>
      <section className="panel data-panel">
        {loading ? (
          <div className="empty-state compact">
            <span>Loading live accounts…</span>
          </div>
        ) : error ? (
          <div className="empty-state compact">
            <strong>Accounts could not be loaded</strong>
            <span>{queryError(error)}</span>
          </div>
        ) : accounts.length === 0 ? (
          <div className="empty-state">
            <strong>Your chart is empty</strong>
            <span>Create an account or post your first journal entry to begin.</span>
          </div>
        ) : (
          <div className="data-table">
            <div className="data-row data-header">
              <span>Account</span>
              <span>Type</span>
              <span>Balance</span>
              <span>Status</span>
              <span />
            </div>
            {accounts.map((account) => (
              <AccountRow key={account.id} account={account} />
            ))}
          </div>
        )}
      </section>
      <NewAccountModal
        open={newAccountOpen}
        onClose={() => setNewAccountOpen(false)}
        onSaved={reload}
      />
      <JournalEntryModal open={entryOpen} onClose={() => setEntryOpen(false)} onSaved={reload} />
    </div>
  );
}

function NewAccountModal({
  open,
  onClose,
  onSaved,
}: {
  open: boolean;
  onClose: () => void;
  onSaved: () => void;
}): React.JSX.Element | null {
  const [number, setNumber] = useState("");
  const [name, setName] = useState("");
  const [type, setType] = useState("ASSET");
  const [state, setState] = useState<"idle" | "saving" | "error">("idle");
  const [error, setError] = useState("");
  const queryClient = useQueryClient();
  const save = useMutation({
    mutationFn: (spec: { account_number: string; account_name: string; account_type: string }) =>
      accountingApi.upsertAccount(spec),
    // A new account moves balances nowhere — but the chart list, overview
    // counts, and reports referencing it must refresh. Scoped to the tenant.
    onSuccess: () => invalidateLedgerWrites(queryClient, activeTenantId() ?? "default"),
  });
  const submit = async (event: React.FormEvent) => {
    event.preventDefault();
    setState("saving");
    setError("");
    try {
      await save.mutateAsync({
        account_number: number.trim(),
        account_name: name.trim(),
        account_type: type,
      });
      onSaved();
      onClose();
      setNumber("");
      setName("");
      setState("idle");
    } catch (reason) {
      setState("error");
      setError(reason instanceof Error ? reason.message : "Account could not be saved.");
    }
  };
  return (
    <ResponsiveModal
      open={open}
      title="New account"
      description="Adds a live account to the chart of accounts."
      onClose={onClose}
    >
      <form className="modal-form" onSubmit={submit}>
        <div className="form-grid">
          <label className="form-field">
            <span>Account number</span>
            <input
              required
              value={number}
              onChange={(event) => setNumber(event.target.value)}
              placeholder="1000"
              autoFocus
            />
          </label>
          <label className="form-field">
            <span>Type</span>
            <select value={type} onChange={(event) => setType(event.target.value)}>
              <option value="ASSET">Asset</option>
              <option value="LIABILITY">Liability</option>
              <option value="EQUITY">Equity</option>
              <option value="REVENUE">Revenue</option>
              <option value="EXPENSE">Expense</option>
            </select>
          </label>
        </div>
        <label className="form-field">
          <span>Account name</span>
          <input
            required
            value={name}
            onChange={(event) => setName(event.target.value)}
            placeholder="Operating cash"
          />
        </label>
        {state === "error" && (
          <div className="notice" role="alert">
            {error}
          </div>
        )}
        <div className="modal-actions">
          <Button variant="quiet" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" disabled={state === "saving"}>
            {state === "saving" ? "Saving…" : "Create account"}
          </Button>
        </div>
      </form>
    </ResponsiveModal>
  );
}

interface EntryLine {
  account: string;
  debit: string;
  credit: string;
}

function JournalEntryModal({
  open,
  onClose,
  onSaved,
}: {
  open: boolean;
  onClose: () => void;
  onSaved: () => void;
}): React.JSX.Element | null {
  const [description, setDescription] = useState("");
  const [valueDate, setValueDate] = useState(() => new Date().toISOString().slice(0, 10));
  const [lines, setLines] = useState<EntryLine[]>([
    { account: "", debit: "", credit: "" },
    { account: "", debit: "", credit: "" },
  ]);
  const [state, setState] = useState<"idle" | "saving" | "error">("idle");
  const [error, setError] = useState("");
  const queryClient = useQueryClient();
  const post = useMutation({
    mutationFn: (spec: Parameters<typeof accountingApi.postJournalEntry>[0]) =>
      accountingApi.postJournalEntry(spec),
    onSuccess: () => invalidateLedgerWrites(queryClient, activeTenantId() ?? "default"),
  });
  const updateLine = (index: number, patch: Partial<EntryLine>) =>
    setLines((current) =>
      current.map((line, lineIndex) => (lineIndex === index ? { ...line, ...patch } : line)),
    );
  const submit = async (event: React.FormEvent) => {
    event.preventDefault();
    setState("saving");
    setError("");
    try {
      // Money-affecting: no optimistic balances — wait for the server, then
      // invalidate only what a journal post can affect. A 409/validation error
      // surfaces via ApiError with the draft preserved (nothing resets on error).
      await post.mutateAsync({
        description: description.trim(),
        value_date: valueDate,
        lines: lines
          .filter((line) => line.account.trim())
          .map((line) => ({
            account_number: line.account.trim(),
            debit_amount: line.debit.trim() || "0.0000",
            credit_amount: line.credit.trim() || "0.0000",
          })),
      });
      onSaved();
      onClose();
      setDescription("");
      setLines([
        { account: "", debit: "", credit: "" },
        { account: "", debit: "", credit: "" },
      ]);
      setState("idle");
    } catch (reason) {
      setState("error");
      setError(reason instanceof Error ? reason.message : "Entry could not be posted.");
    }
  };
  return (
    <ResponsiveModal
      open={open}
      title="Journal entry"
      description="Posts to the ledger immediately once debits equal credits."
      onClose={onClose}
    >
      <form className="modal-form" onSubmit={submit}>
        <div className="form-grid">
          <label className="form-field">
            <span>Description</span>
            <input
              required
              value={description}
              onChange={(event) => setDescription(event.target.value)}
              placeholder="Client deposit"
              autoFocus
            />
          </label>
          <label className="form-field">
            <span>Value date</span>
            <input
              required
              type="date"
              value={valueDate}
              onChange={(event) => setValueDate(event.target.value)}
            />
          </label>
        </div>
        {lines.map((line, index) => (
          <div className="form-grid entry-line" key={index}>
            <label className="form-field">
              <span>Account #{index + 1}</span>
              <input
                required
                value={line.account}
                onChange={(event) => updateLine(index, { account: event.target.value })}
                placeholder="1000"
              />
            </label>
            <label className="form-field">
              <span>Debit</span>
              <input
                value={line.debit}
                onChange={(event) => updateLine(index, { debit: event.target.value })}
                placeholder="0.0000"
                inputMode="decimal"
              />
            </label>
            <label className="form-field">
              <span>Credit</span>
              <input
                value={line.credit}
                onChange={(event) => updateLine(index, { credit: event.target.value })}
                placeholder="0.0000"
                inputMode="decimal"
              />
            </label>
          </div>
        ))}
        <button
          type="button"
          className="text-link"
          onClick={() =>
            setLines((current) => [...current, { account: "", debit: "", credit: "" }])
          }
        >
          ＋ Add line
        </button>
        {state === "error" && (
          <div className="notice" role="alert">
            {error}
          </div>
        )}
        <div className="modal-actions">
          <Button variant="quiet" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" disabled={state === "saving"}>
            {state === "saving" ? "Posting…" : "Post entry"}
          </Button>
        </div>
      </form>
    </ResponsiveModal>
  );
}

function AccountRow({ account }: { account: Account }): React.JSX.Element {
  const [open, setOpen] = useState(false);
  const view = () =>
    navigate(`/app/accounting/accounts/${encodeURIComponent(account.account_number)}`);
  return (
    <div className="data-row">
      <button className="entity-cell row-link" onClick={view}>
        <span className="entity-avatar">{account.account_number.slice(0, 1)}</span>
        <strong>
          {account.account_number} · {account.account_name}
        </strong>
      </button>
      <span>{account.account_type}</span>
      <strong className="money">{account.balance}</strong>
      <Badge tone={account.is_active ? "positive" : "neutral"}>
        {account.is_active ? "Active" : "Inactive"}
      </Badge>
      <div className="row-actions">
        <button
          className="row-menu"
          aria-label={`Actions for ${account.account_name}`}
          onClick={() => setOpen((value) => !value)}
        >
          ···
        </button>
        {open && (
          <div className="row-menu-popover">
            <button onClick={view}>View details</button>
            <button
              onClick={() =>
                navigate(
                  `/app/accounting/accounts/${encodeURIComponent(account.account_number)}?tab=ledger`,
                )
              }
            >
              Open ledger
            </button>
          </div>
        )}
      </div>
    </div>
  );
}

function AccountDetailPage({ number }: { number: string }): React.JSX.Element {
  const tenant = useActiveTenant();
  const detail = useQuery({
    queryKey: workspaceKeys.account(number, tenant),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => accountingApi.account(number, { signal }),
  });
  // Keyset infinite query: the NEWEST window first — the legacy report's
  // ASC+LIMIT truncation could not reach recent rows on deep accounts.
  const ledger = useInfiniteQuery({
    queryKey: workspaceKeys.accountLedger(number, tenant),
    staleTime: stale.accounts,
    queryFn: ({ pageParam, signal }) =>
      accountingApi.accountLedgerPage(number, { cursor: pageParam, limit: 100, signal }),
    initialPageParam: "",
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const account = detail.data?.account ?? null;
  // Pages arrive newest-window → older; render oldest-first by reversing the
  // page order (each page's rows stay chronological).
  const lines = ledger.data
    ? ledger.data.pages
        .slice()
        .reverse()
        .flatMap((p) => p.rows)
    : [];
  const loadOlder = () => void ledger.fetchNextPage();
  const error =
    (detail.error && queryError(detail.error)) || (ledger.error && queryError(ledger.error)) || "";
  if (error)
    return (
      <div className="page">
        <div className="empty-state">
          <strong>Account details are unavailable</strong>
          <span>{error}</span>
          <Button variant="outline" onClick={() => navigate("/app/accounting/accounts")}>
            Back to accounts
          </Button>
        </div>
      </div>
    );
  if (!account || ledger.isLoading)
    return (
      <div className="page">
        <div className="empty-state compact">
          <span>Loading account details…</span>
        </div>
      </div>
    );
  return (
    <div className="page">
      <div className="page-heading">
        <div>
          <button className="text-link" onClick={() => navigate("/app/accounting/accounts")}>
            ← Accounts
          </button>
          <span className="eyebrow">{account.account_type}</span>
          <h1>
            {account.account_number} · {account.account_name}
          </h1>
          <p>
            Current balance <strong className="money">{account.balance}</strong>
          </p>
        </div>
        <Badge tone={account.is_active ? "positive" : "neutral"}>
          {account.is_active ? "Active" : "Inactive"}
        </Badge>
      </div>
      <section className="panel data-panel">
        <div className="panel-heading">
          <div>
            <span className="eyebrow">General ledger</span>
            <h2>Posting history</h2>
          </div>
        </div>
        {lines.length === 0 ? (
          <div className="empty-state compact">
            <span>No postings have reached this account yet.</span>
          </div>
        ) : (
          <div className="data-table">
            {ledger.hasNextPage && (
              <div className="data-row">
                <button
                  className="text-link"
                  onClick={loadOlder}
                  disabled={ledger.isFetchingNextPage}
                >
                  {ledger.isFetchingNextPage ? "Loading…" : "Load older entries"}
                </button>
                <span />
                <span />
                <span />
                <span />
              </div>
            )}
            {lines.map((line) => (
              <div className="data-row" key={line.id}>
                <strong>{line.description}</strong>
                <span>{shortDate(line.posted_at)}</span>
                <strong className="money">
                  {line.debit_amount !== "0.0000" ? line.debit_amount : line.credit_amount}
                </strong>
                <span>Balance {line.running_balance}</span>
                <span />
              </div>
            ))}
          </div>
        )}
      </section>
    </div>
  );
}

function ListPage({
  title,
  eyebrow,
  description,
  rows,
}: {
  title: string;
  eyebrow: string;
  description: string;
  rows: Array<{ title: string; detail: string; amount: string; status: string }>;
}): React.JSX.Element {
  return (
    <div className="page">
      <div className="page-heading">
        <div>
          <span className="eyebrow">{eyebrow}</span>
          <h1>{title}</h1>
          <p>{description}</p>
        </div>
      </div>
      <div className="filter-row">
        <button className="filter active">
          All <span>{rows.length}</span>
        </button>
        <div className="filter-spacer" />
      </div>
      <section className="panel data-panel">
        <div className="data-table">
          <div className="data-row data-header">
            <span>Name</span>
            <span>Details</span>
            <span>Amount</span>
            <span>Status</span>
            <span />
          </div>
          {rows.length === 0 ? (
            <div className="empty-state compact">
              <strong>No live records yet</strong>
              <span>
                Create the first record when this workspace is ready. LedgerMind never fills an
                empty ledger with sample transactions.
              </span>
            </div>
          ) : (
            rows.map((row) => (
              <div className="data-row" key={row.title}>
                <div className="entity-cell">
                  <span className="entity-avatar">{row.title.slice(0, 1)}</span>
                  <strong>{row.title}</strong>
                </div>
                <span>{row.detail}</span>
                <strong className="money">{row.amount}</strong>
                <Badge
                  tone={
                    row.status === "Overdue"
                      ? "danger"
                      : row.status === "Draft"
                        ? "neutral"
                        : "positive"
                  }
                >
                  {row.status}
                </Badge>
                <button
                  className="row-menu"
                  aria-label={`Actions for ${row.title}`}
                  onClick={() => navigate("/app/accounting/accounts")}
                >
                  View related records
                </button>
              </div>
            ))
          )}
        </div>
      </section>
    </div>
  );
}

function BankingPage({ onImport }: { onImport: () => void }): React.JSX.Element {
  const tenant = useActiveTenant();
  const accounts = useQuery({
    queryKey: workspaceKeys.accounts(tenant),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => accountingApi.accounts({ signal }),
  });
  // One aggregate stats call — never a full vault materialization.
  const stats = useQuery({
    queryKey: workspaceKeys.mediaStats(tenant),
    staleTime: stale.media,
    queryFn: ({ signal }) => accountingApi.mediaStats({ signal }),
  });
  const loading = accounts.isLoading || stats.isLoading;
  const error =
    (accounts.error && queryError(accounts.error)) ||
    (stats.error && queryError(stats.error)) ||
    "";
  const data =
    accounts.data && stats.data
      ? {
          cash: accounts.data.accounts.filter((account) =>
            nameMatches(account, "cash", "bank", "checking", "operating"),
          ),
          documents: stats.data.total_objects,
          latestImport: stats.data.latest_created_at
            ? shortDate(stats.data.latest_created_at)
            : "—",
        }
      : null;
  return (
    <div className="page">
      <div className="page-heading">
        <div>
          <span className="eyebrow">Control · Banking</span>
          <h1>Keep every transaction in view.</h1>
          <p>Import statements, match activity, and reconcile without spreadsheet drift.</p>
        </div>
        <div className="heading-actions">
          <Button onClick={onImport}>Import statement</Button>
        </div>
      </div>
      <div className="stats-grid banking-stats">
        <Stat
          label="Cash accounts"
          value={data ? String(data.cash.length) : "—"}
          detail="In the ledger"
        />
        <Stat
          label="Documents in vault"
          value={data ? String(data.documents) : "—"}
          detail="Uploaded files"
        />
        <Stat label="Last imported" value={data?.latestImport ?? "—"} detail="Media vault" />
      </div>
      <div className="overview-grid">
        <section className="panel">
          <div className="panel-heading">
            <div>
              <span className="eyebrow">Accounts</span>
              <h2>Cash & bank accounts</h2>
            </div>
            <Link href="/app/accounting/accounts" className="quiet-link">
              Manage
            </Link>
          </div>
          <div className="account-list">
            {loading ? (
              <div className="empty-state compact">
                <span>Loading live data…</span>
              </div>
            ) : error ? (
              <div className="empty-state compact">
                <strong>Accounts could not be loaded</strong>
                <span>{error}</span>
              </div>
            ) : data && data.cash.length === 0 ? (
              <div className="empty-state compact">
                <strong>No cash accounts yet</strong>
                <span>
                  Create a cash or bank account on the ledger and its balance shows up here.
                </span>
              </div>
            ) : (
              data?.cash.map((account) => (
                <div className="account-row" key={account.id}>
                  <span className="bank-logo">
                    {account.account_name.slice(0, 1).toUpperCase()}
                  </span>
                  <div>
                    <strong>{account.account_name}</strong>
                    <small>{account.account_number}</small>
                  </div>
                  <strong className="money">{account.balance}</strong>
                  <Badge tone={account.is_active ? "positive" : "neutral"}>
                    {account.is_active ? "Active" : "Inactive"}
                  </Badge>
                </div>
              ))
            )}
          </div>
        </section>
        <section className="panel import-panel">
          <span className="import-icon">↑</span>
          <h2>Bring in a statement</h2>
          <p>Statements are stored in the document vault, ready for matching and OCR extraction.</p>
          <Button variant="outline" onClick={onImport}>
            Choose a file
          </Button>
        </section>
      </div>
      <section className="panel activity-panel">
        <div className="panel-heading">
          <div>
            <span className="eyebrow">Transaction inbox</span>
            <h2>Nothing to match yet</h2>
          </div>
        </div>
        <div className="empty-state compact">
          <span>Imported bank lines appear here for matching once a statement is parsed.</span>
        </div>
      </section>
    </div>
  );
}

function ImportModal({
  open,
  onClose,
}: {
  open: boolean;
  onClose: () => void;
}): React.JSX.Element | null {
  const inputRef = useRef<HTMLInputElement>(null);
  const queryClient = useQueryClient();
  const uploadMutation = useMutation({
    mutationFn: (file: File) => accountingApi.uploadMedia(file),
    onSuccess: () => invalidateMediaWrites(queryClient, activeTenantId() ?? "default"),
  });
  const [state, setState] = useState<"idle" | "uploading" | "done" | "error">("idle");
  const [message, setMessage] = useState("");
  const pick = async (file: File | undefined) => {
    if (!file) return;
    setState("uploading");
    setMessage("");
    try {
      const object = await uploadMutation.mutateAsync(file);
      setState("done");
      setMessage(object.original_filename ?? file.name);
    } catch (reason) {
      setState("error");
      setMessage(reason instanceof Error ? reason.message : "Upload failed.");
    }
  };
  return (
    <ResponsiveModal
      open={open}
      title="Import a statement"
      description="Files land in the document vault — nothing posts to the ledger."
      onClose={onClose}
      footer={
        <Button variant="quiet" onClick={onClose}>
          Close
        </Button>
      }
    >
      <div className="upload-zone">
        <span className="upload-icon">↑</span>
        <strong>{state === "uploading" ? "Uploading…" : "Choose a file to store"}</strong>
        <small>Up to 25 MB · stored byte-exact in the vault</small>
        <input
          ref={inputRef}
          type="file"
          hidden
          onChange={(event) => void pick(event.target.files?.[0])}
        />
        <Button
          variant="outline"
          onClick={() => inputRef.current?.click()}
          disabled={state === "uploading"}
        >
          Browse files
        </Button>
      </div>
      {state === "done" && (
        <div className="import-note">
          <span>✓</span>
          <p>
            {message} is in the vault.{" "}
            <Link href="/app/documents" className="text-link" onClick={onClose}>
              Open documents
            </Link>
          </p>
        </div>
      )}
      {state === "error" && (
        <div className="import-note" role="alert">
          <span>⚠</span>
          <p>{message}</p>
        </div>
      )}
    </ResponsiveModal>
  );
}

function InventoryPage(): React.JSX.Element {
  return (
    <div className="page">
      <div className="page-heading">
        <div>
          <span className="eyebrow">Control · Inventory</span>
          <h1>Stock without the guesswork.</h1>
          <p>One warehouse, exact cost, and a clear next move for every item.</p>
        </div>
      </div>
      <section className="panel data-panel">
        <div className="empty-state">
          <strong>No items yet</strong>
          <span>
            Inventory tracking is not connected to this workspace yet — stocked items and their live
            values will appear here once it is.
          </span>
        </div>
      </section>
    </div>
  );
}

function ReportsPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const income = useQuery({
    queryKey: workspaceKeys.incomeStatement(tenant),
    staleTime: stale.reports,
    queryFn: ({ signal }) => accountingApi.incomeStatement({ signal }),
  });
  const balance = useQuery({
    queryKey: workspaceKeys.balanceSheet(tenant),
    staleTime: stale.reports,
    queryFn: ({ signal }) => accountingApi.balanceSheet({ signal }),
  });
  const trial = useQuery({
    queryKey: workspaceKeys.trialBalance(tenant),
    staleTime: stale.reports,
    queryFn: ({ signal }) => accountingApi.trialBalance({ signal }),
  });
  const taxes = useQuery({
    queryKey: workspaceKeys.taxCodes(tenant),
    staleTime: stale.tax,
    queryFn: ({ signal }) => accountingApi.taxCodes({ signal }),
  });
  const loading = income.isLoading || balance.isLoading || trial.isLoading || taxes.isLoading;
  const error =
    (income.error && queryError(income.error)) ||
    (balance.error && queryError(balance.error)) ||
    (trial.error && queryError(trial.error)) ||
    (taxes.error && queryError(taxes.error)) ||
    "";
  const data =
    income.data && balance.data && trial.data && taxes.data
      ? {
          income: income.data,
          balance: balance.data,
          trial: trial.data,
          taxCount: taxes.data.tax_codes.length,
        }
      : null;
  const previewMax = data
    ? [data.income.revenue.total, data.income.expenses.total, data.income.net_income]
        .map(scaledMoney)
        .reduce((max, value) => (value > max ? value : max), 0n)
    : 0n;
  const previewRows = data
    ? [
        { label: "Revenue", value: data.income.revenue.total },
        { label: "Expenses", value: data.income.expenses.total },
        { label: "Net income", value: data.income.net_income, total: true },
      ]
    : [];
  return (
    <div className="page">
      <div className="page-heading">
        <div>
          <span className="eyebrow">Control · Reports</span>
          <h1>Answers, ready when you are.</h1>
          <p>Use a clean view of the books to make the next decision.</p>
        </div>
      </div>
      <div className="report-grid">
        <ReportCard
          title="Profit & loss"
          detail="Revenue, costs, and net income"
          value={data?.income.net_income ?? "—"}
          change="Net income"
          tone="positive"
        />
        <ReportCard
          title="Balance sheet"
          detail="What the business owns and owes"
          value={data?.balance.assets.total ?? "—"}
          change={data ? (data.balance.balanced ? "Balanced" : "Unbalanced") : "—"}
          tone={data && !data.balance.balanced ? "warning" : "positive"}
        />
        <ReportCard
          title="Trial balance"
          detail="Every account in one view"
          value={data?.trial.total_debits ?? "—"}
          change={data ? (data.trial.balanced ? "Balanced" : "Difference") : "—"}
          tone={data && !data.trial.balanced ? "warning" : "positive"}
        />
        <ReportCard
          title="Tax codes"
          detail="Configured on this workspace"
          value={data ? String(data.taxCount) : "—"}
          change="Codes"
          tone="positive"
        />
      </div>
      <section className="panel report-preview">
        <div className="panel-heading">
          <div>
            <span className="eyebrow">Profit & loss</span>
            <h2>{new Date().toLocaleDateString("en-US", { month: "long", year: "numeric" })}</h2>
          </div>
        </div>
        {loading ? (
          <div className="empty-state compact">
            <span>Loading live data…</span>
          </div>
        ) : error ? (
          <div className="empty-state compact">
            <strong>Reports unavailable</strong>
            <span>{error}</span>
          </div>
        ) : previewMax === 0n ? (
          <div className="empty-state compact">
            <span>No revenue or expense activity yet.</span>
          </div>
        ) : (
          <div className="report-bars">
            {previewRows.map((row) => (
              <div key={row.label} className={row.total ? "report-total" : ""}>
                <span>{row.label}</span>
                <i
                  style={{
                    width: `${Math.max(2, Number((scaledMoney(row.value) * 100n) / previewMax))}%`,
                  }}
                />
                <strong>{row.value}</strong>
              </div>
            ))}
          </div>
        )}
      </section>
    </div>
  );
}

function ReportCard({
  title,
  detail,
  value,
  change,
  tone,
}: {
  title: string;
  detail: string;
  value: string;
  change: string;
  tone: "positive" | "warning";
}): React.JSX.Element {
  return (
    <article className="report-card">
      <span className="eyebrow">{title}</span>
      <p>{detail}</p>
      <strong className="money">{value}</strong>
      <Badge tone={tone}>{change}</Badge>
      <span className="report-arrow">↗</span>
    </article>
  );
}

export function AccountingPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const accounts = useQuery({
    queryKey: workspaceKeys.accounts(tenant),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => accountingApi.accounts({ signal }),
  });
  // One bounded tenant-wide page — replaces the per-account ledger fan-out.
  const ledger = useQuery({
    queryKey: [...workspaceKeys.ledger(tenant), { limit: 200 }],
    staleTime: stale.accounts,
    queryFn: ({ signal }) => accountingApi.ledgerPage({ limit: 200, signal }),
  });
  const loading = accounts.isLoading || ledger.isLoading;
  const error =
    (accounts.error && queryError(accounts.error)) ||
    (ledger.error && queryError(ledger.error)) ||
    "";
  const data =
    accounts.data && ledger.data
      ? {
          accounts: accounts.data.accounts,
          lines: ledger.data.entries.map((entry) => ({
            line: { ...entry, running_balance: "" },
            account: entry.account_name,
          })),
        }
      : null;
  const typeLabel = (type: string) =>
    type === "ASSET" || type === "LIABILITY" || type === "EQUITY"
      ? "Balance sheet"
      : "Profit & loss";
  const recent = [...(data?.lines ?? [])]
    .sort((a, b) => b.line.posted_at.localeCompare(a.line.posted_at))
    .slice(0, 5);
  return (
    <div className="page">
      <div className="page-heading">
        <div>
          <span className="eyebrow">Control · Accounting</span>
          <h1>The books, without the bookkeeping maze.</h1>
          <p>Keep the chart of accounts tidy and see every posting in context.</p>
        </div>
        <div className="heading-actions">
          <Button variant="outline" onClick={() => navigate("/app/accounting/accounts")}>
            All accounts
          </Button>
        </div>
      </div>
      <div className="accounting-layout">
        <section className="panel">
          <div className="panel-heading">
            <div>
              <span className="eyebrow">Chart of accounts</span>
              <h2>Live balances</h2>
            </div>
            <Link href="/app/accounting/accounts" className="text-link">
              Manage
            </Link>
          </div>
          {loading ? (
            <div className="empty-state compact">
              <span>Loading live data…</span>
            </div>
          ) : error ? (
            <div className="empty-state compact">
              <strong>Accounts could not be loaded</strong>
              <span>{error}</span>
            </div>
          ) : data && data.accounts.length === 0 ? (
            <div className="empty-state compact">
              <strong>Your chart is empty</strong>
              <span>Create an account to start posting.</span>
            </div>
          ) : (
            data?.accounts.slice(0, 8).map((account) => (
              <div className="ledger-account" key={account.id}>
                <span className="account-number">{account.account_number}</span>
                <div>
                  <strong>{account.account_name}</strong>
                  <small>{typeLabel(account.account_type)}</small>
                </div>
                <strong className="money">{account.balance}</strong>
              </div>
            ))
          )}
        </section>
        <section className="panel journal-preview">
          <div className="panel-heading">
            <div>
              <span className="eyebrow">Journal</span>
              <h2>Recent entries</h2>
            </div>
            <Link href="/app/accounting/accounts" className="text-link">
              Open ledger
            </Link>
          </div>
          {recent.length === 0 ? (
            <div className="empty-state compact">
              <span>No journal postings yet.</span>
            </div>
          ) : (
            recent.map(({ line, account }) => (
              <Activity
                key={line.id}
                title={line.description || "Journal entry"}
                detail={shortDate(line.posted_at)}
                account={account}
                amount={line.debit_amount !== "0.0000" ? line.debit_amount : line.credit_amount}
                status="Posted"
              />
            ))
          )}
        </section>
      </div>
    </div>
  );
}

function DocumentsPage(): React.JSX.Element {
  const inputRef = useRef<HTMLInputElement>(null);
  const queryClient = useQueryClient();
  const tenant = useActiveTenant();
  const media = useInfiniteQuery({
    queryKey: workspaceKeys.media(tenant),
    staleTime: stale.media,
    queryFn: ({ pageParam, signal }) =>
      accountingApi.mediaPage({ cursor: pageParam, limit: 100, signal }),
    initialPageParam: "",
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const objects = media.data?.pages.flatMap((page) => page.objects) ?? [];
  const loading = media.isLoading;
  const error = media.error instanceof Error ? media.error.message : "";
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState("");
  const upload = async (file: File | undefined) => {
    if (!file) return;
    setBusy(true);
    setNotice("");
    try {
      await accountingApi.uploadMedia(file);
      // Targeted invalidation — refetch the vault list only.
      await invalidateMediaWrites(queryClient, tenant);
    } catch (reason) {
      setNotice(reason instanceof Error ? reason.message : "Upload failed.");
    } finally {
      setBusy(false);
    }
  };
  const download = async (object: MediaObject) => {
    try {
      const { blob, name } = await accountingApi.downloadMedia(object.id);
      const url = URL.createObjectURL(blob);
      const anchor = document.createElement("a");
      anchor.href = url;
      anchor.download = object.original_filename ?? name;
      anchor.click();
      URL.revokeObjectURL(url);
    } catch (reason) {
      setNotice(reason instanceof Error ? reason.message : "Download failed.");
    }
  };
  return (
    <div className="page">
      <div className="page-heading">
        <div>
          <span className="eyebrow">Control · Documents</span>
          <h1>Everything sent, stored, and safe.</h1>
          <p>Invoices, receipts, and statements stay attached to the work they explain.</p>
        </div>
        <div className="heading-actions">
          <input
            ref={inputRef}
            type="file"
            hidden
            onChange={(event) => void upload(event.target.files?.[0])}
          />
          <Button onClick={() => inputRef.current?.click()} disabled={busy}>
            {busy ? "Uploading…" : "Upload document"}
          </Button>
        </div>
      </div>
      <section className="panel data-panel">
        <div className="panel-heading">
          <div>
            <span className="eyebrow">Document vault</span>
            <h2>Recent files</h2>
          </div>
        </div>
        {notice && (
          <div className="empty-state compact" role="alert">
            <span>{notice}</span>
          </div>
        )}
        {loading ? (
          <div className="empty-state compact">
            <span>Loading live data…</span>
          </div>
        ) : error ? (
          <div className="empty-state compact">
            <strong>Documents could not be loaded</strong>
            <span>{error}</span>
          </div>
        ) : objects.length === 0 ? (
          <div className="empty-state">
            <strong>The vault is empty</strong>
            <span>Upload a document to keep it attached to this workspace.</span>
          </div>
        ) : (
          <div className="data-table">
            <div className="data-row data-header">
              <span>Document</span>
              <span>Size</span>
              <span>Uploaded</span>
              <span>Type</span>
              <span />
            </div>
            {objects.map((object) => {
              const name =
                object.original_filename ?? object.object_key.split("/").at(-1) ?? object.id;
              return (
                <div className="data-row" key={object.id}>
                  <div className="entity-cell">
                    <span className="entity-avatar">▤</span>
                    <strong>{name}</strong>
                  </div>
                  <span>{`${Math.max(1, Math.round(object.size_bytes / 1024))} KB`}</span>
                  <strong>{shortDate(object.created_at)}</strong>
                  <Badge>{(object.content_type.split("/").at(-1) ?? "file").toUpperCase()}</Badge>
                  <button
                    className="row-menu"
                    aria-label={`Download ${name}`}
                    onClick={() => void download(object)}
                  >
                    ↓
                  </button>
                </div>
              );
            })}
            {media.hasNextPage && (
              <div className="data-row">
                <button
                  className="text-link"
                  onClick={() => void media.fetchNextPage()}
                  disabled={media.isFetchingNextPage}
                >
                  {media.isFetchingNextPage ? "Loading…" : "Load more documents"}
                </button>
                <span />
                <span />
                <span />
                <span />
              </div>
            )}
          </div>
        )}
      </section>
    </div>
  );
}

function CloudAiCard(): React.JSX.Element {
  const [status, setStatus] = useState<LocalStatus | null>(null);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    void localStatus().then(setStatus);
  }, []);
  const connected = Boolean(status?.cloud?.connected);
  const refresh = () => void localStatus().then(setStatus);
  return (
    <section className="panel settings-section">
      <div className="panel-heading">
        <div>
          <span className="eyebrow">Cloud AI</span>
          <h2>Hosted inference</h2>
        </div>
        <Badge tone={connected ? "positive" : "neutral"}>
          {connected ? "Connected" : "Not connected"}
        </Badge>
      </div>
      <p className="muted">
        Everything else — ledger, vault, OCR, reconciliation — runs fully offline on this machine.
        Only Copilot chat calls out to the hosted model, and only after you connect your account.
      </p>
      <div className="team-row">
        <span className="user-avatar">✦</span>
        <div>
          <strong>
            {connected ? (status?.cloud?.model ?? "Hosted model") : "No cloud session"}
          </strong>
          <small>
            {connected
              ? "Requests are signed with your account token"
              : "Copilot stays disabled until connected"}
          </small>
        </div>
        {connected || authConfigured() ? (
          <Button
            variant={connected ? "outline" : "primary"}
            onClick={() => {
              if (connected) {
                setBusy(true);
                void disconnectCloud()
                  .then(refresh)
                  .finally(() => setBusy(false));
              } else {
                void beginCloudConnect();
              }
            }}
            disabled={busy}
          >
            {connected ? "Disconnect" : "Connect account"}
          </Button>
        ) : (
          <Badge>Sign-in not configured</Badge>
        )}
      </div>
      {status?.ocr && (
        <div className="team-row">
          <span className="user-avatar team-muted">▤</span>
          <div>
            <strong>On-device OCR</strong>
            <small>
              {status.ocr.models_bundled
                ? "Bundled models — ready"
                : "Models not bundled — set LEDGERMIND_OCR_MODELS_DIR"}
            </small>
          </div>
          <Badge tone={status.ocr.models_bundled ? "positive" : "neutral"}>
            {status.ocr.models_bundled ? "Ready" : "Unavailable"}
          </Badge>
        </div>
      )}
      {status?.data_dir && (
        <p className="muted">
          Data directory: <code>{status.data_dir}</code>
        </p>
      )}
    </section>
  );
}

function EnableTaxPackModal({
  pack,
  onClose,
  onEnabled,
}: {
  pack: TaxPack;
  onClose: () => void;
  onEnabled: () => void;
}): React.JSX.Element {
  const [jurisdiction, setJurisdiction] = useState(pack.jurisdictions[0]?.id ?? "");
  const [registrationNumber, setRegistrationNumber] = useState("");
  const [overrides, setOverrides] = useState<Record<string, string>>({});
  const [state, setState] = useState<"idle" | "saving" | "error">("idle");
  const [error, setError] = useState("");
  const selected = pack.jurisdictions.find((entry) => entry.id === jurisdiction);
  const submit = async (event: React.FormEvent) => {
    event.preventDefault();
    setState("saving");
    setError("");
    const account_map = Object.fromEntries(
      Object.entries(overrides).filter(([, value]) => value.trim() !== ""),
    );
    try {
      await accountingApi.enableTaxPack({
        pack_id: pack.pack_id,
        jurisdiction,
        registration_number: registrationNumber.trim(),
        account_map,
      });
      // onEnabled invalidates the tenant's tax domain keys.
      onEnabled();
      onClose();
    } catch (reason) {
      setState("error");
      setError(reason instanceof Error ? reason.message : "The pack could not be enabled.");
    }
  };
  return (
    <ResponsiveModal
      open
      title={`Enable ${pack.display_name}`}
      description={pack.notes ?? undefined}
      onClose={onClose}
    >
      <form className="modal-form" onSubmit={submit}>
        <label className="form-field">
          <span>Jurisdiction</span>
          <select
            value={jurisdiction}
            onChange={(event) => setJurisdiction(event.target.value)}
            required
          >
            {pack.jurisdictions.map((entry) => (
              <option key={entry.id} value={entry.id}>
                {entry.name} ({entry.id}) · {entry.code_count} codes
              </option>
            ))}
          </select>
        </label>
        {selected && selected.codes.length > 0 && (
          <p className="form-footnote">
            Enables codes like {selected.codes.slice(0, 4).join(", ")}.
          </p>
        )}
        <label className="form-field">
          <span>{pack.registration_label}</span>
          <input
            value={registrationNumber}
            onChange={(event) => setRegistrationNumber(event.target.value)}
            placeholder={pack.registration_hint ?? "Optional"}
          />
        </label>
        {pack.approximate && (
          <p className="form-footnote">
            Rates are statewide approximations — verify the combined rate for each filing address.
          </p>
        )}
        {pack.account_roles.length > 0 && (
          <div className="form-grid">
            {pack.account_roles.map((role) => (
              <label className="form-field" key={role.role}>
                <span>{role.role.replaceAll("_", " ").toLowerCase()} account</span>
                <input
                  value={overrides[role.role] ?? ""}
                  onChange={(event) =>
                    setOverrides((current) => ({ ...current, [role.role]: event.target.value }))
                  }
                  placeholder={`Default: ${role.suggested_number} ${role.suggested_name}`}
                />
              </label>
            ))}
          </div>
        )}
        {state === "error" && (
          <div className="notice" role="alert">
            {error}
          </div>
        )}
        <div className="modal-actions">
          <Button variant="quiet" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" disabled={state === "saving" || jurisdiction === ""}>
            {state === "saving" ? "Enabling…" : "Enable pack"}
          </Button>
        </div>
      </form>
    </ResponsiveModal>
  );
}

function TaxResolvePreview({
  registrations,
}: {
  registrations: TaxRegistration[];
}): React.JSX.Element {
  const active = registrations.filter((entry) => entry.is_active);
  const [registrationId, setRegistrationId] = useState("");
  const [counterpartyCountry, setCounterpartyCountry] = useState("");
  const [counterpartyRegion, setCounterpartyRegion] = useState("");
  const [homeRegion, setHomeRegion] = useState("");
  const [direction, setDirection] = useState("OUTPUT");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [rows, setRows] = useState<TaxResolveSuggestion[] | null>(null);
  const check = async (event: React.FormEvent) => {
    event.preventDefault();
    setBusy(true);
    setError("");
    try {
      const response = await accountingApi.resolveTax({
        registration_id: registrationId || undefined,
        counterparty_country: counterpartyCountry,
        counterparty_region: counterpartyRegion,
        home_region: homeRegion,
        direction,
      });
      setRows(response.suggestions);
    } catch (reason) {
      setRows(null);
      setError(reason instanceof Error ? reason.message : "Resolve failed.");
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="tax-resolve">
      <form className="form-grid" onSubmit={check}>
        {active.length > 1 && (
          <label className="form-field">
            <span>Registration</span>
            <select
              value={registrationId}
              onChange={(event) => setRegistrationId(event.target.value)}
            >
              <option value="">All active</option>
              {active.map((entry) => (
                <option key={entry.id} value={entry.id}>
                  {entry.jurisdiction} · {entry.pack_id}
                </option>
              ))}
            </select>
          </label>
        )}
        <label className="form-field">
          <span>Counterparty country</span>
          <input
            value={counterpartyCountry}
            onChange={(event) => setCounterpartyCountry(event.target.value.toUpperCase())}
            placeholder="DE"
            maxLength={2}
          />
        </label>
        <label className="form-field">
          <span>Counterparty region</span>
          <input
            value={counterpartyRegion}
            onChange={(event) => setCounterpartyRegion(event.target.value.toUpperCase())}
            placeholder="MH"
          />
        </label>
        <label className="form-field">
          <span>Home region</span>
          <input
            value={homeRegion}
            onChange={(event) => setHomeRegion(event.target.value.toUpperCase())}
            placeholder="KA"
          />
        </label>
        <label className="form-field">
          <span>Direction</span>
          <select value={direction} onChange={(event) => setDirection(event.target.value)}>
            <option value="OUTPUT">Output (sale)</option>
            <option value="INPUT">Input (purchase)</option>
          </select>
        </label>
        <div className="modal-actions">
          <Button type="submit" variant="outline" disabled={busy}>
            {busy ? "Checking…" : "Resolve codes"}
          </Button>
        </div>
      </form>
      {error && (
        <div className="notice" role="alert">
          {error}
        </div>
      )}
      {rows && rows.length === 0 && (
        <p className="form-footnote">No tax codes match this supply scenario.</p>
      )}
      {rows && rows.length > 0 && (
        <div>
          {rows.map((row) => (
            <div className="team-row" key={`${row.registration_id}-${row.code}`}>
              <strong>{row.code}</strong>
              <div>
                <strong>{row.name}</strong>
                <small>{row.reason}</small>
              </div>
              <Badge tone={row.available ? "positive" : "warning"}>
                {row.supply.replaceAll("_", " ")}
              </Badge>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

function TaxSettingsCard(): React.JSX.Element {
  const tenant = useActiveTenant();
  const queryClient = useQueryClient();
  const packs = useQuery({
    queryKey: workspaceKeys.taxPacks(tenant),
    staleTime: stale.taxPacks,
    queryFn: ({ signal }) => accountingApi.taxPacks({ signal }),
  });
  const registrations = useQuery({
    queryKey: workspaceKeys.taxRegistrations(tenant),
    staleTime: stale.tax,
    queryFn: ({ signal }) => accountingApi.taxRegistrations({ signal }),
  });
  const data =
    packs.data && registrations.data
      ? { packs: packs.data.packs, registrations: registrations.data.registrations }
      : null;
  const loading = packs.isLoading || registrations.isLoading;
  const error =
    (packs.error && queryError(packs.error)) ||
    (registrations.error && queryError(registrations.error)) ||
    "";
  const invalidate = () => void invalidateTaxWrites(queryClient, tenant);
  const [enabling, setEnabling] = useState<TaxPack | null>(null);
  const [busy, setBusy] = useState("");
  const [actionError, setActionError] = useState("");
  const act = async (key: string, fn: () => Promise<unknown>) => {
    setBusy(key);
    setActionError("");
    try {
      await fn();
      // A tax change touches the codes domain and the reports reading it —
      // nothing else.
      await invalidateTaxWrites(queryClient, tenant);
    } catch (reason) {
      setActionError(
        reason instanceof Error ? reason.message : "The request could not be completed.",
      );
    } finally {
      setBusy("");
    }
  };
  const packName = (packId: string) =>
    data?.packs.find((pack) => pack.pack_id === packId)?.display_name ?? packId;
  return (
    <section className="panel settings-section wide">
      <div className="panel-heading">
        <div>
          <span className="eyebrow">Tax</span>
          <h2>Jurisdiction packs</h2>
        </div>
      </div>
      {loading ? (
        <div className="empty-state compact">
          <span>Loading live data…</span>
        </div>
      ) : error ? (
        <div className="empty-state compact" role="alert">
          <strong>Tax packs unavailable</strong>
          <span>{error}</span>
        </div>
      ) : (
        <>
          {actionError && (
            <div className="notice" role="alert">
              {actionError}
            </div>
          )}
          {(data?.registrations ?? []).map((registration) => (
            <div className="team-row" key={registration.id}>
              <span className="account-number">{registration.jurisdiction.slice(0, 2)}</span>
              <div>
                <strong>
                  {packName(registration.pack_id)} · {registration.jurisdiction}
                </strong>
                <small>
                  v{registration.pack_version}
                  {registration.registration_number
                    ? ` · ${registration.registration_number}`
                    : " · no registration number"}
                </small>
              </div>
              {registration.update_available && <Badge tone="warning">Update</Badge>}
              <Badge tone={registration.is_active ? "positive" : "neutral"}>
                {registration.is_active ? "Active" : "Disabled"}
              </Badge>
              {registration.is_active && registration.update_available && (
                <Button
                  variant="quiet"
                  disabled={busy === registration.id}
                  onClick={() =>
                    void act(registration.id, () =>
                      accountingApi.upgradeTaxRegistration(registration.id),
                    )
                  }
                >
                  {busy === registration.id ? "Updating…" : "Update"}
                </Button>
              )}
              {registration.is_active ? (
                <Button
                  variant="quiet"
                  disabled={busy === registration.id}
                  onClick={() =>
                    void act(registration.id, () =>
                      accountingApi.disableTaxRegistration(registration.id),
                    )
                  }
                >
                  Disable
                </Button>
              ) : (
                <Button
                  variant="quiet"
                  disabled={busy === registration.id}
                  onClick={() =>
                    void act(registration.id, () =>
                      accountingApi.enableTaxPack({
                        pack_id: registration.pack_id,
                        jurisdiction: registration.jurisdiction,
                        registration_number: registration.registration_number,
                        account_map: registration.account_map,
                      }),
                    )
                  }
                >
                  Re-enable
                </Button>
              )}
            </div>
          ))}
          {(data?.registrations ?? []).length === 0 && (
            <div className="empty-state compact">
              <strong>No jurisdictions enabled</strong>
              <span>Enable a pack below to get its tax codes in this workspace.</span>
            </div>
          )}
          {(data?.packs ?? []).map((pack) => (
            <div className="team-row" key={pack.pack_id}>
              <div>
                <strong>{pack.display_name}</strong>
                <small>
                  v{pack.version} · {pack.jurisdictions.length} jurisdiction
                  {pack.jurisdictions.length === 1 ? "" : "s"}
                  {pack.provider ? " · smart supply rules" : ""}
                  {pack.approximate ? " · approximate rates" : ""}
                </small>
              </div>
              <Button variant="outline" onClick={() => setEnabling(pack)}>
                Enable
              </Button>
            </div>
          ))}
          {(data?.registrations ?? []).some((entry) => entry.is_active) && (
            <TaxResolvePreview registrations={data?.registrations ?? []} />
          )}
        </>
      )}
      {enabling && (
        <EnableTaxPackModal
          pack={enabling}
          onClose={() => setEnabling(null)}
          onEnabled={invalidate}
        />
      )}
    </section>
  );
}

function SettingsPage(): React.JSX.Element {
  useActiveTenant();
  const { data, isLoading: loading } = useQuery({
    queryKey: workspaceKeys.tenants(),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => accountingApi.tenants({ signal }),
  });
  const active = useSyncExternalStore(onWorkspaceChange, activeWorkspace);
  const tenant =
    data?.tenant_mappings.find(
      (mapping) => mapping.tenant_id === (active?.tenant_id ?? activeTenantId()),
    ) ?? data?.tenant_mappings[0];
  const label = tenant?.label ?? tenant?.name;
  return (
    <div className="page">
      <div className="page-heading">
        <div>
          <span className="eyebrow">Workspace</span>
          <h1>Settings that stay out of the way.</h1>
          <p>Set sensible defaults once. Keep the decisions close to the work.</p>
        </div>
      </div>
      <div className="settings-grid">
        <section className="panel settings-section">
          <div className="panel-heading">
            <div>
              <span className="eyebrow">Workspace</span>
              <h2>{label ?? "Current workspace"}</h2>
            </div>
            <Badge tone="positive">Active</Badge>
          </div>
          {loading ? (
            <div className="empty-state compact">
              <span>Loading live data…</span>
            </div>
          ) : (
            <div className="team-row">
              <span className="user-avatar">{(label ?? "W").slice(0, 1).toUpperCase()}</span>
              <div>
                <strong>{label ?? "Workspace"}</strong>
                <small>
                  {tenant?.tenant_id}
                  {tenant?.scopes ? ` · ${tenant.scopes.length} scopes` : ""}
                </small>
              </div>
              <Badge tone="positive">{isLocalRuntime() ? "Local session" : "Signed in"}</Badge>
            </div>
          )}
        </section>
        {isLocalRuntime() && <CloudAiCard />}
        <TaxSettingsCard />
      </div>
    </div>
  );
}

function InboxPage({ onCopilot }: { onCopilot: () => void }): React.JSX.Element {
  // Server-side bounded pending feed — an API failure surfaces as an error,
  // not as a falsely empty inbox.
  const tenant = useActiveTenant();
  const {
    data,
    error,
    isLoading: loading,
  } = useQuery({
    queryKey: workspaceKeys.suggestions(tenant),
    staleTime: stale.feed,
    queryFn: ({ signal }) => accountingApi.pendingSuggestions(50, { signal }),
  });
  const pending = (data ?? []).filter((suggestion) => suggestion.status === "PENDING");
  return (
    <div className="page">
      <div className="page-heading">
        <div>
          <span className="eyebrow">Workspace · Inbox</span>
          <h1>The work worth your attention.</h1>
          <p>A quiet queue for overdue invoices, imports, approvals, and Copilot suggestions.</p>
        </div>
        <Button onClick={onCopilot}>Ask Copilot</Button>
      </div>
      {loading ? (
        <section className="panel">
          <div className="empty-state compact">
            <span>Loading live data…</span>
          </div>
        </section>
      ) : error ? (
        <section className="panel">
          <div className="empty-state compact">
            <strong>Inbox unavailable</strong>
            <span>{queryError(error)}</span>
          </div>
        </section>
      ) : pending.length === 0 ? (
        <section className="panel">
          <div className="empty-state">
            <strong>Nothing needs review</strong>
            <span>Copilot proposals and approvals land here as they are created.</span>
          </div>
        </section>
      ) : (
        <section className="inbox-grid">
          {pending.map((suggestion, index) => (
            <InboxCard
              key={suggestion.id ?? index}
              tone="neutral"
              icon="✦"
              title={`${suggestion.suggestion_type.replaceAll("_", " ")} suggestion`}
              detail={suggestion.proposed_amount ?? `Status · ${suggestion.status}`}
              action="Ask Copilot"
              onAction={onCopilot}
            />
          ))}
        </section>
      )}
    </div>
  );
}

function AutomationsPage({ onCopilot }: { onCopilot: () => void }): React.JSX.Element {
  const tenant = useActiveTenant();
  const {
    data,
    error,
    isLoading: loading,
  } = useQuery({
    queryKey: workspaceKeys.automations(tenant),
    staleTime: stale.feed,
    queryFn: ({ signal }) => accountingApi.automations({ signal }),
  });
  return (
    <div className="page">
      <div className="page-heading">
        <div>
          <span className="eyebrow">Control · Automations</span>
          <h1>Let the routine run itself.</h1>
          <p>Set safe, reviewable rules for reminders, categorization, and matching.</p>
        </div>
        <Button onClick={onCopilot}>Ask Copilot</Button>
      </div>
      {loading ? (
        <section className="panel">
          <div className="empty-state compact">
            <span>Loading live data…</span>
          </div>
        </section>
      ) : error ? (
        <section className="panel">
          <div className="empty-state compact">
            <strong>Automations unavailable</strong>
            <span>{queryError(error)}</span>
          </div>
        </section>
      ) : (data ?? []).length === 0 ? (
        <section className="panel">
          <div className="empty-state">
            <strong>No automations yet</strong>
            <span>Ask Copilot to draft a rule — every automation it proposes lands here.</span>
          </div>
        </section>
      ) : (
        <section className="automation-grid">
          {data?.map((automation, index) => (
            <article className="panel automation-card" key={automation.id ?? index}>
              <Badge tone="positive">Configured</Badge>
              <h2>{automation.name}</h2>
              <p>
                {automation.required_scope
                  ? `Terminal scope · ${automation.required_scope}`
                  : "Read-only automation"}
                {automation.created_at ? ` · Created ${shortDate(automation.created_at)}` : ""}
              </p>
            </article>
          ))}
        </section>
      )}
    </div>
  );
}

function MessagesPage(): React.JSX.Element {
  return (
    <div className="page">
      <div className="page-heading">
        <div>
          <span className="eyebrow">Workspace · Messages</span>
          <h1>Conversations tied to the work.</h1>
          <p>
            Messages are distinct from your review queue and will appear here when shared through
            the workspace bridge.
          </p>
        </div>
      </div>
      <section className="panel">
        <div className="empty-state">
          <strong>No messages yet</strong>
          <span>Start a conversation from a record when there is someone to involve.</span>
        </div>
      </section>
    </div>
  );
}

function InboxCard({
  tone,
  icon,
  title,
  detail,
  action,
  onAction,
}: {
  tone: "warning" | "neutral" | "positive";
  icon: string;
  title: string;
  detail: string;
  action: string;
  onAction?: () => void;
}): React.JSX.Element {
  return (
    <article className="inbox-card">
      <span className={`attention-icon ${tone}`}>{icon}</span>
      <span className="eyebrow">Needs attention</span>
      <h2>{title}</h2>
      <p>{detail}</p>
      <button className="text-link" onClick={onAction}>
        {action} →
      </button>
    </article>
  );
}

function RoutePage({
  path,
  onImport,
  onCopilot,
}: {
  path: string;
  onImport: () => void;
  onCopilot: () => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  if (path === "/app/overview" || path === "/app" || path === "/app/")
    return <Overview onCopilot={() => window.dispatchEvent(new Event("open-copilot"))} />;
  if (path.startsWith("/app/accounting/accounts/"))
    return <AccountDetailPage number={decodeURIComponent(path.split("/").pop() ?? "")} />;
  if (path === "/app/accounting/accounts" || path === "/app/accounting")
    return <LiveAccountsPage />;
  if (path.includes("sales/invoices"))
    return (
      <ListPage
        eyebrow="Sales"
        title="Invoices"
        description="Keep revenue moving from draft to paid."
        rows={[]}
      />
    );
  if (path.includes("sales/customers"))
    return (
      <ContactsPage
        tenant={tenant}
        kind="CUSTOMER"
        eyebrow="Sales"
        title="Customers"
        description="Know who is buying, paying, and ready for the next conversation."
        singular="Customer"
      />
    );
  if (path.includes("purchases/bills"))
    return (
      <ListPage
        eyebrow="Purchases"
        title="Bills"
        description="Know what is due and why."
        rows={[]}
      />
    );
  if (path.includes("purchases/vendors"))
    return (
      <ContactsPage
        tenant={tenant}
        kind="VENDOR"
        eyebrow="Purchases"
        title="Vendors"
        description="Keep suppliers, terms, and outgoing cash easy to understand."
        singular="Vendor"
      />
    );
  if (path.includes("banking")) return <BankingPage onImport={onImport} />;
  if (path.includes("inventory")) return <InventoryPage />;
  if (path.includes("reports")) return <ReportsPage />;
  if (path.includes("documents")) return <DocumentsPage />;
  if (path.includes("settings")) return <SettingsPage />;
  if (path.includes("accounting")) return <LiveAccountsPage />;
  if (path.includes("inbox")) return <InboxPage onCopilot={onCopilot} />;
  if (path.includes("messages")) return <MessagesPage />;
  if (path.includes("automations")) return <AutomationsPage onCopilot={onCopilot} />;
  return <Overview onCopilot={onCopilot} />;
}

function Marketing(): React.JSX.Element {
  return (
    <main className="marketing">
      <header className="marketing-nav">
        <Link href="/" className="brand">
          <span className="brand-mark small">L</span>
          <strong>LedgerMind</strong>
        </Link>
        <nav>
          <Link href="/features">Product</Link>
          <Link href="/security">Security</Link>
          <Link href="/app/overview">Sign in</Link>
          <Button onClick={() => navigate("/app/onboarding")}>
            {isLocalRuntime() ? "Open your books" : "Create workspace"}
          </Button>
        </nav>
      </header>
      <section className="marketing-hero">
        <div className="hero-copy">
          <span className="eyebrow">The calm side of finance</span>
          <h1>
            Run the business.
            <br />
            <em>Know the numbers.</em>
          </h1>
          <p>
            LedgerMind brings invoices, bills, bank activity, inventory, and the answers behind them
            into one clear workspace.
          </p>
          <div className="hero-actions">
            <Button onClick={() => navigate("/app/onboarding")}>
              {isLocalRuntime() ? "Open your books" : "Create your workspace"} <span>→</span>
            </Button>
            <Link href="/features" className="text-link">
              See how it works <span>↗</span>
            </Link>
          </div>
        </div>
        <div className="hero-product">
          <div className="product-window">
            <div className="product-top">
              <span className="brand-mark tiny">L</span>
              <span>Overview</span>
              <span className="product-dots">•••</span>
            </div>
            <div className="product-content">
              <span className="eyebrow">Today</span>
              <h3>Welcome back</h3>
              <div className="product-line">
                <span />
                <span />
                <span />
                <span />
                <span />
                <span />
                <span />
              </div>
              <div className="product-copilot">
                <span className="brand-mark tiny">L</span>
                <span>
                  <small>Copilot</small>
                  <strong>Ask anything about the books</strong>
                </span>
                <span>→</span>
              </div>
            </div>
          </div>
        </div>
      </section>
      <section className="marketing-proof">
        <span>Built for the moments between the spreadsheet and the decision.</span>
        <div>
          <strong>Exact money</strong>
          <strong>One source of truth</strong>
          <strong>Human-approved AI</strong>
        </div>
      </section>
      <section className="marketing-plain">
        <div>
          <span className="eyebrow">Less accounting theatre</span>
          <h2>
            Every screen answers
            <br />
            one useful question.
          </h2>
        </div>
        <p>
          What came in? What is due? What changed? LedgerMind keeps the detail close and the noise
          out—whether you’re on a phone between meetings or at a desk closing the month.
        </p>
      </section>
    </main>
  );
}

export function App(): React.JSX.Element {
  const path = usePathname();
  const [copilotOpen, setCopilotOpen] = useState(false);
  const [searchOpen, setSearchOpen] = useState(false);
  const [importOpen, setImportOpen] = useState(false);
  const token = readAccessToken();
  useEffect(() => {
    const open = () => setCopilotOpen(true);
    window.addEventListener("open-copilot", open);
    return () => window.removeEventListener("open-copilot", open);
  }, []);
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "k") {
        event.preventDefault();
        setSearchOpen(true);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
  const appRoute = path.startsWith("/app");
  const isPublic = path === "/" || path === "/features" || path === "/security";
  if (path === "/auth/callback") return <AuthCallback />;
  if (isPublic && path === "/") return <Marketing />;
  if (path === "/features" || path === "/security") return <Marketing />;
  if (appRoute && !token) return <SignInGate />;
  if (!appRoute) return <Marketing />;
  if (path === "/app/onboarding") {
    // Local mode is single-tenant: the workspace is provisioned at boot, so
    // onboarding would create books the session can never reach.
    return isLocalRuntime() ? <Redirect to="/app/overview" /> : <Onboarding />;
  }
  return (
    <div className={`app-shell ${copilotOpen ? "copilot-docked" : ""}`}>
      <Sidebar path={path} onCopilot={() => setCopilotOpen(true)} />
      <TopBar
        path={path}
        onCopilot={() => setCopilotOpen(true)}
        onSearch={() => setSearchOpen(true)}
      />
      <main className="main-content">
        <RoutePage
          path={path}
          onImport={() => setImportOpen(true)}
          onCopilot={() => setCopilotOpen(true)}
        />
      </main>
      <MobileNav path={path} onCopilot={() => setCopilotOpen(true)} />
      <Copilot open={copilotOpen} onClose={() => setCopilotOpen(false)} />
      <ImportModal open={importOpen} onClose={() => setImportOpen(false)} />
      <ResponsiveModal
        open={searchOpen}
        title="Search LedgerMind"
        description="Jump to a record, report, or action."
        onClose={() => setSearchOpen(false)}
      >
        <label className="search-field">
          <span>⌕</span>
          <input autoFocus placeholder="Try ‘overdue invoices’ or ‘journal entry’" />
        </label>
        <div className="quick-search">
          <button
            onClick={() => {
              setSearchOpen(false);
              navigate("/app/sales/invoices");
            }}
          >
            <span>↗</span>
            <strong>Invoices</strong>
            <small>Search sales records</small>
          </button>
          <button
            onClick={() => {
              setSearchOpen(false);
              navigate("/app/banking");
            }}
          >
            <span>▣</span>
            <strong>Banking</strong>
            <small>Review transactions</small>
          </button>
          <button
            onClick={() => {
              setSearchOpen(false);
              setCopilotOpen(true);
            }}
          >
            <span>✦</span>
            <strong>Ask Copilot</strong>
            <small>Ask about your workspace</small>
          </button>
        </div>
      </ResponsiveModal>
    </div>
  );
}
