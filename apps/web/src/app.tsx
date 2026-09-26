import { useEffect, useState } from "react";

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
import { Link, navigate, usePathname } from "./lib/router";
import { isLocalRuntime, runtimeConfig } from "./lib/runtime-config";
import { Badge, Button, EntityPicker, ResponsiveModal, Stat } from "./components/primitives";
import { Copilot } from "./components/copilot";
import { accountingApi, type Account, type LedgerLine } from "./lib/accounting-api";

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
  return (
    <aside className="sidebar">
      <div className="brand">
        <span className="brand-mark small">L</span>
        <span className="brand-word">LedgerMind</span>
      </div>
      <button className="workspace-switcher">
        <span className="workspace-avatar">A</span>
        <span>
          <strong>Acme Studio</strong>
          <small>Base · USD</small>
        </span>
        <span className="chevron">⌄</span>
      </button>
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
        <button
          className="user-row"
          onClick={() => {
            // Local mode has no external identity — the session token is
            // re-minted on every launch, so signing out is a no-op.
            if (isLocalRuntime()) return;
            signOut();
            navigate("/");
          }}
        >
          <span className="user-avatar">JS</span>
          <span>
            <strong>Jainam Shah</strong>
            <small>Owner</small>
          </span>
          <span className="chevron">⋯</span>
        </button>
      </div>
    </aside>
  );
}

function TopBar({
  onCopilot,
  onSearch,
}: {
  onCopilot: () => void;
  onSearch: () => void;
}): React.JSX.Element {
  return (
    <header className="topbar">
      <div className="mobile-brand">
        <span className="brand-mark small">L</span>
        <strong>LedgerMind</strong>
      </div>
      <div className="breadcrumbs">
        <span>Workspace</span>
        <span>/</span>
        <strong>Overview</strong>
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

function Overview({ onCopilot }: { onCopilot: () => void }): React.JSX.Element {
  return (
    <div className="page">
      <div className="page-heading">
        <div>
          <span className="eyebrow">Monday, September 21</span>
          <h1>Good morning, Jainam</h1>
          <p>Here’s the financial pulse for Acme Studio.</p>
        </div>
        <div className="heading-actions">
          <Button variant="outline" onClick={onCopilot}>
            ✦ Ask Copilot
          </Button>
          <Button onClick={() => navigate("/app/sales/invoices/new")}>＋ New invoice</Button>
        </div>
      </div>
      <section className="stats-grid">
        <Stat label="Cash position" value="$84,260.0000" detail="+8.4%" tone="positive" />
        <Stat label="Receivables" value="$18,420.0000" detail="6 open" />
        <Stat label="Payables" value="$9,860.0000" detail="3 due soon" tone="warning" />
        <Stat label="Net income" value="$27,184.0000" detail="This quarter" tone="positive" />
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
            <Attention
              icon="↗"
              title="4 invoices are overdue"
              detail="$6,420.0000 · Oldest is 18 days"
              action="Review invoices"
              href="/app/sales/invoices"
              tone="warning"
            />
            <Attention
              icon="▣"
              title="12 bank transactions to match"
              detail="Last import · Sep 20"
              action="Open banking"
              href="/app/banking"
            />
            <Attention
              icon="□"
              title="2 items are below reorder point"
              detail="Packaging supplies"
              action="View inventory"
              href="/app/inventory"
              tone="danger"
            />
          </div>
        </section>
        <section className="panel cash-panel">
          <div className="panel-heading">
            <div>
              <span className="eyebrow">Cash movement</span>
              <h2>Last 30 days</h2>
            </div>
            <button className="quiet-link">USD · Sep 1–30⌄</button>
          </div>
          <div className="chart">
            <div className="chart-line">
              <span style={{ height: "34%" }} />
              <span style={{ height: "45%" }} />
              <span style={{ height: "38%" }} />
              <span style={{ height: "66%" }} />
              <span style={{ height: "53%" }} />
              <span style={{ height: "72%" }} />
              <span style={{ height: "62%" }} />
              <span style={{ height: "84%" }} />
              <span style={{ height: "78%" }} />
              <span style={{ height: "92%" }} />
            </div>
            <div className="chart-axis">
              <span>Sep 1</span>
              <span>Sep 15</span>
              <span>Sep 30</span>
            </div>
          </div>
          <div className="chart-legend">
            <span>
              <i className="dot incoming" />
              Money in <strong>$32,840.0000</strong>
            </span>
            <span>
              <i className="dot outgoing" />
              Money out <strong>$18,240.0000</strong>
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
          <Link href="/app/accounting/ledger" className="text-link">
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
          <Activity
            title="Invoice INV-1048 paid"
            detail="Northstar Labs · Today, 10:42"
            account="Accounts receivable"
            amount="+$4,280.0000"
            status="Paid"
          />
          <Activity
            title="Bank statement imported"
            detail="Chase Operating · Yesterday"
            account="Banking"
            amount="12 transactions"
            status="Review"
            warning
          />
          <Activity
            title="Bill approved"
            detail="Paper & Co. · Yesterday"
            account="Office supplies"
            amount="$840.0000"
            status="Posted"
          />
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
  const [accounts, setAccounts] = useState<Account[]>([]);
  const [error, setError] = useState("");
  const [loading, setLoading] = useState(true);
  useEffect(() => {
    let cancelled = false;
    void accountingApi
      .accounts()
      .then(({ accounts: result }) => !cancelled && setAccounts(result))
      .catch(
        (reason: unknown) =>
          !cancelled &&
          setError(reason instanceof Error ? reason.message : "Could not load accounts."),
      )
      .finally(() => !cancelled && setLoading(false));
    return () => {
      cancelled = true;
    };
  }, []);
  return (
    <div className="page">
      <div className="page-heading">
        <div>
          <span className="eyebrow">Control · Accounting</span>
          <h1>Chart of accounts</h1>
          <p>Live balances from your ledger.</p>
        </div>
        <Button onClick={() => navigate("/app/accounting/journal/new")}>＋ Journal entry</Button>
      </div>
      <section className="panel data-panel">
        {loading ? (
          <div className="empty-state compact">
            <span>Loading live accounts…</span>
          </div>
        ) : error ? (
          <div className="empty-state compact">
            <strong>Accounts could not be loaded</strong>
            <span>{error}</span>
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
    </div>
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
  const [account, setAccount] = useState<Account | null>(null);
  const [lines, setLines] = useState<LedgerLine[]>([]);
  const [error, setError] = useState("");
  useEffect(() => {
    let cancelled = false;
    void Promise.all([accountingApi.account(number), accountingApi.ledger(number)])
      .then(([detail, ledger]) => {
        if (!cancelled) {
          setAccount(detail.account);
          setLines(ledger.lines ?? []);
        }
      })
      .catch(
        (reason: unknown) =>
          !cancelled &&
          setError(reason instanceof Error ? reason.message : "Could not load account."),
      )
      .finally(() => !cancelled && !account && undefined);
    return () => {
      cancelled = true;
    };
  }, [number]);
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
  if (!account)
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
            {lines.map((line) => (
              <div className="data-row" key={line.entry_id}>
                <strong>{line.description}</strong>
                <span>{line.value_date}</span>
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
  primary,
  rows,
  onPicker,
}: {
  title: string;
  eyebrow: string;
  description: string;
  primary: string;
  rows: Array<{ title: string; detail: string; amount: string; status: string }>;
  onPicker: () => void;
}): React.JSX.Element {
  return (
    <div className="page">
      <div className="page-heading">
        <div>
          <span className="eyebrow">{eyebrow}</span>
          <h1>{title}</h1>
          <p>{description}</p>
        </div>
        <div className="heading-actions">
          <Button variant="outline" onClick={onPicker}>
            ⌕ Find customer
          </Button>
          <Button>{primary}</Button>
        </div>
      </div>
      <div className="filter-row">
        <button className="filter active">
          All <span>{rows.length}</span>
        </button>
        <button className="filter">
          Needs attention <span>2</span>
        </button>
        <button className="filter">
          Drafts <span>1</span>
        </button>
        <div className="filter-spacer" />
        <button className="filter">Filter⌄</button>
        <button className="filter">Export</button>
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
  return (
    <div className="page">
      <div className="page-heading">
        <div>
          <span className="eyebrow">Control · Banking</span>
          <h1>Keep every transaction in view.</h1>
          <p>Import statements, match activity, and reconcile without spreadsheet drift.</p>
        </div>
        <div className="heading-actions">
          <Button variant="outline">＋ Connect bank</Button>
          <Button onClick={onImport}>Import statement</Button>
        </div>
      </div>
      <div className="stats-grid banking-stats">
        <Stat label="To review" value="12" detail="Needs action" tone="warning" />
        <Stat label="Matched this month" value="184" detail="96.4%" tone="positive" />
        <Stat label="Cash accounts" value="3" detail="Connected" />
        <Stat label="Last imported" value="Sep 20" detail="Chase Operating" />
      </div>
      <div className="overview-grid">
        <section className="panel">
          <div className="panel-heading">
            <div>
              <span className="eyebrow">Accounts</span>
              <h2>Connected cash</h2>
            </div>
            <button className="quiet-link">Manage</button>
          </div>
          <div className="account-list">
            <div className="account-row">
              <span className="bank-logo">C</span>
              <div>
                <strong>Chase Operating</strong>
                <small>•••• 4208 · Synced 8 min ago</small>
              </div>
              <strong className="money">$62,840.0000</strong>
              <Badge tone="positive">Healthy</Badge>
            </div>
            <div className="account-row">
              <span className="bank-logo green">A</span>
              <div>
                <strong>Axis Business</strong>
                <small>•••• 1180 · Synced yesterday</small>
              </div>
              <strong className="money">₹21,420.0000</strong>
              <Badge tone="warning">Review</Badge>
            </div>
          </div>
        </section>
        <section className="panel import-panel">
          <span className="import-icon">↑</span>
          <h2>Bring in a statement</h2>
          <p>
            CSV, OFX, and QFX files are supported. We’ll preview duplicates before anything is
            added.
          </p>
          <Button variant="outline" onClick={onImport}>
            Choose a file
          </Button>
        </section>
      </div>
      <section className="panel activity-panel">
        <div className="panel-heading">
          <div>
            <span className="eyebrow">Transaction inbox</span>
            <h2>12 transactions need a decision</h2>
          </div>
          <button className="text-link">Review all</button>
        </div>
        <div className="activity-table">
          <div className="activity-row header">
            <span>Transaction</span>
            <span>Account</span>
            <span>Amount</span>
            <span>Match</span>
          </div>
          <Activity
            title="STRIPE · Payout"
            detail="Sep 20 · Imported from Chase"
            account="Sales receipts"
            amount="+$4,280.0000"
            status="Suggested"
          />
          <Activity
            title="Notion Labs"
            detail="Sep 20 · Software"
            account="Operating expenses"
            amount="-$120.0000"
            status="Needs match"
            warning
          />
          <Activity
            title="AWS · Monthly usage"
            detail="Sep 19 · Cloud services"
            account="Operating expenses"
            amount="-$840.0000"
            status="Suggested"
          />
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
  return (
    <ResponsiveModal
      open={open}
      title="Import a statement"
      description="Preview first. Nothing posts until you confirm."
      onClose={onClose}
      footer={
        <>
          <Button variant="quiet" onClick={onClose}>
            Cancel
          </Button>
          <Button onClick={onClose}>Review preview</Button>
        </>
      }
    >
      <div className="upload-zone">
        <span className="upload-icon">↑</span>
        <strong>Drop CSV, OFX, or QFX here</strong>
        <small>Up to 25 MB · exact amounts preserved</small>
        <Button variant="outline">Browse files</Button>
      </div>
      <div className="import-note">
        <span>◎</span>
        <p>
          We’ll identify duplicates using the account, date, exact amount, and normalized reference
          before importing.
        </p>
      </div>
    </ResponsiveModal>
  );
}

function InventoryPage(): React.JSX.Element {
  const rows = [
    {
      title: "Packaging box · Large",
      detail: "SKU PKG-L · 42 on hand",
      amount: "$1,260.0000",
      status: "Healthy",
    },
    {
      title: "Canvas tote",
      detail: "SKU TOTE-01 · 8 on hand",
      amount: "$312.0000",
      status: "Reorder",
    },
    {
      title: "Branded notebook",
      detail: "SKU NOTE-04 · 0 on hand",
      amount: "$0.0000",
      status: "Out of stock",
    },
  ];
  return (
    <div className="page">
      <div className="page-heading">
        <div>
          <span className="eyebrow">Control · Inventory</span>
          <h1>Stock without the guesswork.</h1>
          <p>One warehouse, exact cost, and a clear next move for every item.</p>
        </div>
        <div className="heading-actions">
          <Button variant="outline">＋ New item</Button>
          <Button>＋ Receive stock</Button>
        </div>
      </div>
      <div className="stats-grid">
        <Stat label="Inventory value" value="$18,420.0000" detail="At weighted cost" />
        <Stat label="Units on hand" value="286" detail="Across 34 items" />
        <Stat label="Low stock" value="4" detail="Reorder soon" tone="warning" />
        <Stat label="Stock health" value="98.2%" detail="This month" tone="positive" />
      </div>
      <section className="panel data-panel">
        <div className="panel-heading">
          <div>
            <span className="eyebrow">Catalog</span>
            <h2>Items to keep moving</h2>
          </div>
          <button className="text-link">Export inventory</button>
        </div>
        <div className="data-table">
          <div className="data-row data-header">
            <span>Item</span>
            <span>Quantity</span>
            <span>Value</span>
            <span>Status</span>
            <span />
          </div>
          {rows.map((row) => (
            <div className="data-row" key={row.title}>
              <div className="entity-cell">
                <span className="entity-avatar">{row.title.slice(0, 1)}</span>
                <strong>{row.title}</strong>
              </div>
              <span>{row.detail}</span>
              <strong className="money">{row.amount}</strong>
              <Badge
                tone={
                  row.status === "Out of stock"
                    ? "danger"
                    : row.status === "Reorder"
                      ? "warning"
                      : "positive"
                }
              >
                {row.status}
              </Badge>
              <button className="row-menu" aria-label={`Actions for ${row.title}`}>
                ···
              </button>
            </div>
          ))}
        </div>
      </section>
    </div>
  );
}

function ReportsPage(): React.JSX.Element {
  return (
    <div className="page">
      <div className="page-heading">
        <div>
          <span className="eyebrow">Control · Reports</span>
          <h1>Answers, ready when you are.</h1>
          <p>Use a clean view of the books to make the next decision.</p>
        </div>
        <div className="heading-actions">
          <button className="filter active">Sep 1–30, 2026⌄</button>
          <Button variant="outline">Export PDF</Button>
        </div>
      </div>
      <div className="report-grid">
        <ReportCard
          title="Profit & loss"
          detail="Revenue, costs, and net income"
          value="$27,184.0000"
          change="+12.8%"
          tone="positive"
        />
        <ReportCard
          title="Balance sheet"
          detail="What the business owns and owes"
          value="$84,260.0000"
          change="Balanced"
          tone="positive"
        />
        <ReportCard
          title="Trial balance"
          detail="Every account in one view"
          value="0.0000"
          change="Difference"
          tone="positive"
        />
        <ReportCard
          title="Tax summary"
          detail="Collected and recoverable"
          value="$4,820.0000"
          change="6 codes active"
          tone="warning"
        />
      </div>
      <section className="panel report-preview">
        <div className="panel-heading">
          <div>
            <span className="eyebrow">Profit & loss</span>
            <h2>September 2026</h2>
          </div>
          <button className="text-link">Open full report →</button>
        </div>
        <div className="report-bars">
          <div>
            <span>Revenue</span>
            <i style={{ width: "88%" }} />
            <strong>$46,820.0000</strong>
          </div>
          <div>
            <span>Cost of sales</span>
            <i style={{ width: "42%" }} />
            <strong>$11,240.0000</strong>
          </div>
          <div>
            <span>Operating expenses</span>
            <i style={{ width: "31%" }} />
            <strong>$8,396.0000</strong>
          </div>
          <div className="report-total">
            <span>Net income</span>
            <i style={{ width: "58%" }} />
            <strong>$27,184.0000</strong>
          </div>
        </div>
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
  return (
    <div className="page">
      <div className="page-heading">
        <div>
          <span className="eyebrow">Control · Accounting</span>
          <h1>The books, without the bookkeeping maze.</h1>
          <p>Keep the chart of accounts tidy and see every posting in context.</p>
        </div>
        <div className="heading-actions">
          <Button variant="outline">＋ New account</Button>
          <Button>＋ Journal entry</Button>
        </div>
      </div>
      <div className="accounting-layout">
        <section className="panel">
          <div className="panel-heading">
            <div>
              <span className="eyebrow">Chart of accounts</span>
              <h2>Default accounts</h2>
            </div>
            <button className="text-link">Manage</button>
          </div>
          {[
            "1000 · Cash",
            "1100 · Accounts receivable",
            "2000 · Accounts payable",
            "4000 · Sales revenue",
            "6000 · Operating expenses",
          ].map((account, index) => (
            <div className="ledger-account" key={account}>
              <span className="account-number">{account.slice(0, 4)}</span>
              <div>
                <strong>{account.slice(7)}</strong>
                <small>{index < 3 ? "Balance sheet" : "Profit & loss"}</small>
              </div>
              <strong className="money">
                {["62,840.0000", "18,420.0000", "9,860.0000", "46,820.0000", "8,396.0000"][index]}
              </strong>
            </div>
          ))}
        </section>
        <section className="panel journal-preview">
          <div className="panel-heading">
            <div>
              <span className="eyebrow">Journal</span>
              <h2>Recent entries</h2>
            </div>
            <Link href="/app/accounting/ledger" className="text-link">
              Open ledger
            </Link>
          </div>
          <Activity
            title="Invoice INV-1048"
            detail="Today, 10:42 · Posted"
            account="Accounts receivable"
            amount="$4,280.0000"
            status="Balanced"
          />
          <Activity
            title="Bill BILL-220"
            detail="Yesterday · Posted"
            account="Operating expenses"
            amount="$840.0000"
            status="Balanced"
          />
          <Activity
            title="Opening balance"
            detail="Sep 01 · System"
            account="Owner equity"
            amount="$72,000.0000"
            status="Balanced"
          />
        </section>
      </div>
    </div>
  );
}

function DocumentsPage(): React.JSX.Element {
  return (
    <div className="page">
      <div className="page-heading">
        <div>
          <span className="eyebrow">Control · Documents</span>
          <h1>Everything sent, stored, and safe.</h1>
          <p>Invoices, receipts, and statements stay attached to the work they explain.</p>
        </div>
        <Button>Upload document</Button>
      </div>
      <section className="panel data-panel">
        <div className="panel-heading">
          <div>
            <span className="eyebrow">Document vault</span>
            <h2>Recent files</h2>
          </div>
          <button className="text-link">Manage storage</button>
        </div>
        <div className="data-table">
          <div className="data-row data-header">
            <span>Document</span>
            <span>Context</span>
            <span>Uploaded</span>
            <span>Type</span>
            <span />
          </div>
          {[
            {
              title: "INV-1048 · Northstar Labs.pdf",
              detail: "Invoice · Sales",
              amount: "Today, 10:42",
              status: "PDF",
            },
            {
              title: "September statement.qfx",
              detail: "Chase Operating · Banking",
              amount: "Yesterday",
              status: "QFX",
            },
            {
              title: "BILL-220 · Paper & Co.pdf",
              detail: "Bill · Purchases",
              amount: "Sep 19",
              status: "PDF",
            },
          ].map((row) => (
            <div className="data-row" key={row.title}>
              <div className="entity-cell">
                <span className="entity-avatar">▤</span>
                <strong>{row.title}</strong>
              </div>
              <span>{row.detail}</span>
              <strong>{row.amount}</strong>
              <Badge>{row.status}</Badge>
              <button className="row-menu" aria-label={`Actions for ${row.title}`}>
                ···
              </button>
            </div>
          ))}
        </div>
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

function SettingsPage(): React.JSX.Element {
  return (
    <div className="page">
      <div className="page-heading">
        <div>
          <span className="eyebrow">Workspace</span>
          <h1>Settings that stay out of the way.</h1>
          <p>Set sensible defaults once. Keep the decisions close to the work.</p>
        </div>
        <Button>Save changes</Button>
      </div>
      <div className="settings-grid">
        <section className="panel settings-section">
          <div className="panel-heading">
            <div>
              <span className="eyebrow">Workspace defaults</span>
              <h2>Acme Studio</h2>
            </div>
            <Badge tone="positive">Active</Badge>
          </div>
          <label className="form-field">
            <span>Workspace name</span>
            <input defaultValue="Acme Studio" />
          </label>
          <div className="form-grid">
            <label className="form-field">
              <span>Base currency</span>
              <select defaultValue="USD">
                <option>USD · US dollar</option>
                <option>INR · Indian rupee</option>
                <option>EUR · Euro</option>
              </select>
            </label>
            <label className="form-field">
              <span>Fiscal year starts</span>
              <select defaultValue="January">
                <option>January</option>
                <option>April</option>
                <option>July</option>
              </select>
            </label>
          </div>
        </section>
        <section className="panel settings-section">
          <div className="panel-heading">
            <div>
              <span className="eyebrow">Team access</span>
              <h2>Invite the people who help</h2>
            </div>
            <button className="text-link">Invite →</button>
          </div>
          <div className="team-row">
            <span className="user-avatar">JS</span>
            <div>
              <strong>Jainam Shah</strong>
              <small>Owner · All workspace access</small>
            </div>
            <Badge tone="positive">You</Badge>
          </div>
          <div className="team-row">
            <span className="user-avatar team-muted">AP</span>
            <div>
              <strong>ap@acmestudio.com</strong>
              <small>Accountant · Invited Sep 20</small>
            </div>
            <Badge>Pending</Badge>
          </div>
        </section>
        {isLocalRuntime() && <CloudAiCard />}
      </div>
    </div>
  );
}

function InboxPage({ onCopilot }: { onCopilot: () => void }): React.JSX.Element {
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
      <section className="inbox-grid">
        <InboxCard
          tone="warning"
          icon="↗"
          title="4 overdue invoices"
          detail="$6,420.0000 · Oldest is 18 days late"
          action="Review sales"
        />
        <InboxCard
          tone="neutral"
          icon="▣"
          title="12 bank transactions"
          detail="Suggested matches are ready"
          action="Open banking"
        />
        <InboxCard
          tone="positive"
          icon="✦"
          title="1 Copilot suggestion"
          detail="Categorize your recurring software spend"
          action="Review proposal"
        />
      </section>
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
}: {
  tone: "warning" | "neutral" | "positive";
  icon: string;
  title: string;
  detail: string;
  action: string;
}): React.JSX.Element {
  return (
    <article className="inbox-card">
      <span className={`attention-icon ${tone}`}>{icon}</span>
      <span className="eyebrow">Needs attention</span>
      <h2>{title}</h2>
      <p>{detail}</p>
      <button className="text-link">{action} →</button>
    </article>
  );
}

function RoutePage({
  path,
  onPicker,
  onImport,
  onCopilot,
}: {
  path: string;
  onPicker: () => void;
  onImport: () => void;
  onCopilot: () => void;
}): React.JSX.Element {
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
        primary="＋ New invoice"
        onPicker={onPicker}
        rows={[
          {
            title: "Northstar Labs",
            detail: "INV-1048 · Due Sep 30",
            amount: "$4,280.0000",
            status: "Paid",
          },
          {
            title: "Mosaic Works",
            detail: "INV-1047 · Due Sep 18",
            amount: "$2,140.0000",
            status: "Overdue",
          },
          {
            title: "Tandem Studio",
            detail: "INV-1046 · Due Oct 04",
            amount: "$1,820.0000",
            status: "Sent",
          },
        ]}
      />
    );
  if (path.includes("sales/customers"))
    return (
      <ListPage
        eyebrow="Sales"
        title="Customers"
        description="Know who is buying, paying, and ready for the next conversation."
        primary="＋ New customer"
        onPicker={onPicker}
        rows={[
          {
            title: "Northstar Labs",
            detail: "northstar.example · 6 invoices",
            amount: "$12,400.0000",
            status: "Active",
          },
          {
            title: "Mosaic Works",
            detail: "mosaic.example · 3 invoices",
            amount: "$2,180.0000",
            status: "Active",
          },
          {
            title: "Tandem Studio",
            detail: "tandem.example · Last paid Sep 18",
            amount: "$0.0000",
            status: "Active",
          },
        ]}
      />
    );
  if (path.includes("purchases/bills"))
    return (
      <ListPage
        eyebrow="Purchases"
        title="Bills"
        description="Know what is due and why."
        primary="＋ New bill"
        onPicker={onPicker}
        rows={[
          {
            title: "Paper & Co.",
            detail: "BILL-220 · Due Sep 25",
            amount: "$840.0000",
            status: "Approved",
          },
          {
            title: "Cloud Harbor",
            detail: "BILL-219 · Due Sep 28",
            amount: "$420.0000",
            status: "Draft",
          },
          {
            title: "Studio Rent",
            detail: "BILL-218 · Due Oct 01",
            amount: "$1,200.0000",
            status: "Scheduled",
          },
        ]}
      />
    );
  if (path.includes("purchases/vendors"))
    return (
      <ListPage
        eyebrow="Purchases"
        title="Vendors"
        description="Keep suppliers, terms, and outgoing cash easy to understand."
        primary="＋ New vendor"
        onPicker={onPicker}
        rows={[
          {
            title: "Paper & Co.",
            detail: "Office supplies · Net 30",
            amount: "$840.0000",
            status: "Active",
          },
          {
            title: "Cloud Harbor",
            detail: "Infrastructure · Net 15",
            amount: "$420.0000",
            status: "Active",
          },
          {
            title: "Studio Rent",
            detail: "Property · Monthly",
            amount: "$1,200.0000",
            status: "Active",
          },
        ]}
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
  if (path.includes("automations"))
    return (
      <div className="page">
        <div className="page-heading">
          <div>
            <span className="eyebrow">Control · Automations</span>
            <h1>Let the routine run itself.</h1>
            <p>Set safe, reviewable rules for reminders, categorization, and matching.</p>
          </div>
          <Button onClick={onCopilot}>＋ New automation</Button>
        </div>
        <section className="automation-grid">
          <article className="panel automation-card">
            <Badge tone="positive">Active</Badge>
            <h2>Weekly overdue reminder</h2>
            <p>Every Monday · Draft reminders for invoices more than 7 days overdue.</p>
            <span className="text-link">View rule →</span>
          </article>
          <article className="panel automation-card">
            <Badge>Paused</Badge>
            <h2>Suggest software category</h2>
            <p>When a bank line contains a known vendor, ask before categorizing.</p>
            <span className="text-link">Review rule →</span>
          </article>
        </section>
      </div>
    );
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
          <Button onClick={() => navigate("/app/onboarding")}>Create workspace</Button>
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
              Create your workspace <span>→</span>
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
              <span className="eyebrow">Monday, September 21</span>
              <h3>Good morning, Jainam</h3>
              <div className="product-stats">
                <span>
                  <small>Cash position</small>
                  <strong>$84,260</strong>
                </span>
                <span>
                  <small>Receivables</small>
                  <strong>$18,420</strong>
                </span>
              </div>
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
                  <strong>4 invoices need attention</strong>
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
  const [pickerOpen, setPickerOpen] = useState(false);
  const [importOpen, setImportOpen] = useState(false);
  const [selectedCustomer, setSelectedCustomer] = useState<string | undefined>();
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
  if (path === "/app/onboarding") return <Onboarding />;
  return (
    <div className={`app-shell ${copilotOpen ? "copilot-docked" : ""}`}>
      <Sidebar path={path} onCopilot={() => setCopilotOpen(true)} />
      <TopBar onCopilot={() => setCopilotOpen(true)} onSearch={() => setSearchOpen(true)} />
      <main className="main-content">
        <RoutePage
          path={path}
          onPicker={() => setPickerOpen(true)}
          onImport={() => setImportOpen(true)}
          onCopilot={() => setCopilotOpen(true)}
        />
      </main>
      <MobileNav path={path} onCopilot={() => setCopilotOpen(true)} />
      <Copilot open={copilotOpen} onClose={() => setCopilotOpen(false)} />
      <EntityPicker
        open={pickerOpen}
        title="Customer"
        options={[]}
        value={selectedCustomer}
        onSelect={(option) => setSelectedCustomer(option.id)}
        onClose={() => setPickerOpen(false)}
        onCreate={() => setPickerOpen(false)}
      />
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
