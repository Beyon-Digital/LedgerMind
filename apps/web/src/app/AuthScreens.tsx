import { useEffect, useState } from "react";

import { Button, LogoMark, Select, Surface, Text, TextField } from "@finops/ui";
import {
  authConfigured,
  beginSignIn,
  bootstrapLocalSession,
  completeCloudConnect,
  consumeAuthIntent,
  consumeCallback,
  exchangeCallback,
  readAccessToken,
} from "../lib/auth";
import { Link, navigate } from "../lib/router";
import { isLocalRuntime, runtimeConfig } from "../lib/runtime-config";

export function SignInGate(): React.JSX.Element {
  const start = () => {
    sessionStorage.setItem("ledgermind.after_sign_in", window.location.pathname);
    void beginSignIn();
  };
  if (isLocalRuntime()) {
    // Local mode: the loopback session token is minted at bootstrap; landing
    // here means that mint failed. Retry re-asks the embedded runtime.
    return (
      <main className="lm-gate">
        <Surface tone="primary" radius="3xl" bordered elevation="lg" className="lm-gate-card">
          <LogoMark />
          <div>
            <Text as="h1" variant="title" color="primary">
              Local session unavailable.
            </Text>
            <Text variant="body" color="secondary" style={{ display: "block", marginTop: 8 }}>
              The embedded runtime did not issue a session. This usually means it is still starting.
            </Text>
          </div>
          <Button
            onClick={() => {
              void bootstrapLocalSession()
                .then(() => window.location.reload())
                .catch(() => undefined);
            }}
          >
            Retry connection
          </Button>
        </Surface>
      </main>
    );
  }
  return (
    <main className="lm-gate">
      <Surface tone="primary" radius="3xl" bordered elevation="lg" className="lm-gate-card">
        <LogoMark />
        <div>
          <Text as="h1" variant="title" color="primary">
            Accounting that keeps its calm.
          </Text>
          <Text variant="body" color="secondary" style={{ display: "block", marginTop: 8 }}>
            Your workspace is ready when you are. Sign in to continue to the books.
          </Text>
        </div>
        {authConfigured() ? (
          <Button onClick={start}>Sign in securely</Button>
        ) : (
          <Surface tone="secondary" radius="lg" style={{ padding: 12 }}>
            <Text variant="smallMedium" color="primary">
              Local auth is not configured.
            </Text>
            <Text variant="small" color="secondary" style={{ display: "block", marginTop: 4 }}>
              Set VITE_AUTH_ISSUER_URL, VITE_AUTH_CLIENT_ID, and VITE_AUTH_AUDIENCE to connect your
              identity provider.
            </Text>
          </Surface>
        )}
        <Link href="/">
          <Text variant="small" color="accent">
            Back to product overview
          </Text>
        </Link>
      </Surface>
    </main>
  );
}

// Module-level claim: React StrictMode mounts the callback effect twice, and
// the second pass must not re-run the exchange — it would consume the
// (already-removed) cloud intent and store the issuer token as the local
// bearer. The claim survives effect re-runs for the page's lifetime, which is
// fine because the callback URL is single-use.
let authCallbackClaimed = false;

export function AuthCallback(): React.JSX.Element {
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
    <main className="lm-gate">
      <Surface tone="primary" radius="3xl" bordered elevation="lg" className="lm-gate-card">
        <LogoMark />
        <div>
          <Text as="h1" variant="title" color="primary">
            One moment.
          </Text>
          <Text variant="body" color="secondary" style={{ display: "block", marginTop: 8 }}>
            {message}
          </Text>
        </div>
        {message.includes("could not") || message.includes("incomplete") ? (
          <Button variant="secondary" onClick={() => navigate("/app/onboarding")}>
            Try again
          </Button>
        ) : null}
      </Surface>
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

export function Onboarding(): React.JSX.Element {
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
    <main className="lm-gate">
      <Surface
        tone="primary"
        radius="3xl"
        bordered
        elevation="lg"
        className="lm-gate-card"
        style={{ maxWidth: 560 }}
      >
        <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
          <LogoMark size={28} />
          <Text variant="caption" color="tertiary" style={{ textTransform: "uppercase" }}>
            Workspace setup
          </Text>
        </div>
        <div>
          <Text as="h1" variant="title" color="primary">
            Tell us about the business.
          </Text>
          <Text variant="body" color="secondary" style={{ display: "block", marginTop: 8 }}>
            We’ll create a clean chart of accounts and keep these choices editable as you grow.
          </Text>
        </div>
        <form className="lm-form" onSubmit={submit}>
          <TextField
            required
            value={name}
            onChange={(e) => setName(e.currentTarget.value)}
            placeholder="Business or workspace name"
            aria-label="Workspace name"
            autoFocus
          />
          <div className="lm-form-grid">
            <Select
              value={country}
              onChange={(e) => setCountry(e.currentTarget.value)}
              aria-label="Country"
            >
              <option value="IN">India</option>
              <option value="US">United States</option>
              <option value="GB">United Kingdom</option>
              <option value="AU">Australia</option>
            </Select>
            <Select
              value={currency}
              onChange={(e) => setCurrency(e.currentTarget.value)}
              aria-label="Base currency"
            >
              <option value="INR">INR · Indian rupee</option>
              <option value="USD">USD · US dollar</option>
              <option value="EUR">EUR · Euro</option>
              <option value="GBP">GBP · Pound sterling</option>
            </Select>
          </div>
          <div className="lm-choice-grid" role="radiogroup" aria-label="What do you sell?">
            {(
              [
                { id: "service", title: "Services", detail: "Projects, retainers, consulting" },
                { id: "retail", title: "Products", detail: "Stock, sales, and inventory" },
              ] as const
            ).map((choice) => (
              <button
                key={choice.id}
                type="button"
                className="lm-choice"
                data-selected={businessType === choice.id}
                onClick={() => setBusinessType(choice.id)}
              >
                <Text variant="smallMedium" color="primary">
                  {choice.title}
                </Text>
                <Text variant="caption" color="tertiary">
                  {choice.detail}
                </Text>
              </button>
            ))}
          </div>
          {state === "error" ? (
            <Surface tone="secondary" radius="md" style={{ padding: 10 }} role="alert">
              <Text variant="small" style={{ color: "var(--lm-danger-default)" }}>
                {error}
              </Text>
            </Surface>
          ) : null}
          <Button type="submit" loading={state === "saving"}>
            {state === "saving" ? "Creating workspace…" : "Create workspace"}
          </Button>
          <Text variant="caption" color="tertiary">
            You can invite your team after setup.
          </Text>
        </form>
      </Surface>
    </main>
  );
}

export function Marketing(): React.JSX.Element {
  return (
    <main className="lm-marketing">
      <header className="lm-marketing-nav">
        <Link href="/">
          <span style={{ display: "inline-flex", alignItems: "center", gap: 10 }}>
            <LogoMark size={28} />
            <Text variant="headingSm" color="primary">
              LedgerMind
            </Text>
          </span>
        </Link>
        <nav>
          <Link href="/features">
            <Text variant="small" color="secondary">
              Product
            </Text>
          </Link>
          <Link href="/security">
            <Text variant="small" color="secondary">
              Security
            </Text>
          </Link>
          <Link href="/app/overview">
            <Text variant="small" color="secondary">
              Sign in
            </Text>
          </Link>
          <Button size="sm" onClick={() => navigate("/app/onboarding")}>
            {isLocalRuntime() ? "Open your books" : "Create workspace"}
          </Button>
        </nav>
      </header>
      <section className="lm-hero">
        <div>
          <Text variant="caption" color="tertiary" style={{ textTransform: "uppercase" }}>
            The calm side of finance
          </Text>
          <Text
            as="h1"
            variant="display"
            color="primary"
            style={{ display: "block", marginTop: 10, fontSize: 44, lineHeight: "52px" }}
          >
            Run the business.
            <br />
            Know the numbers.
          </Text>
          <p>
            LedgerMind brings invoices, bills, bank activity, inventory, and the answers behind them
            into one clear workspace.
          </p>
          <div className="lm-hero-actions">
            <Button size="lg" onClick={() => navigate("/app/onboarding")}>
              {isLocalRuntime() ? "Open your books" : "Create your workspace"}
            </Button>
            <Link href="/features" className="fu-link">
              See how it works
            </Link>
          </div>
        </div>
        <div className="lm-product-window" aria-hidden="true">
          <div
            style={{
              display: "flex",
              alignItems: "center",
              gap: 8,
              padding: "12px 16px",
              borderBottom: "1px solid var(--lm-border-default)",
            }}
          >
            <LogoMark size={20} />
            <Text variant="smallMedium" color="primary">
              Overview
            </Text>
          </div>
          <div style={{ padding: 20, display: "flex", flexDirection: "column", gap: 12 }}>
            <Text variant="caption" color="tertiary">
              Today
            </Text>
            <Text variant="heading" color="primary">
              Welcome back
            </Text>
            <div style={{ display: "flex", gap: 6, alignItems: "flex-end", height: 64 }}>
              {[40, 62, 30, 78, 52, 64, 88].map((h, i) => (
                <span
                  key={i}
                  className="fu-bar"
                  style={{
                    flex: 1,
                    height: h,
                    borderRadius: 5,
                    background: i % 2 ? "var(--lm-border-strong)" : "var(--lm-accent-default)",
                  }}
                />
              ))}
            </div>
            <Surface
              tone="secondary"
              radius="lg"
              style={{ padding: 12, display: "flex", gap: 10, alignItems: "center" }}
            >
              <LogoMark size={20} />
              <div>
                <Text variant="caption" color="tertiary">
                  Copilot
                </Text>
                <Text variant="smallMedium" color="primary">
                  Ask anything about the books
                </Text>
              </div>
            </Surface>
          </div>
        </div>
      </section>
      <section className="lm-marketing-proof">
        <Text variant="small" color="secondary">
          Built for the moments between the spreadsheet and the decision.
        </Text>
        <div>
          <Text variant="smallMedium" color="primary">
            Exact money
          </Text>
          <Text variant="smallMedium" color="primary">
            One source of truth
          </Text>
          <Text variant="smallMedium" color="primary">
            Human-approved AI
          </Text>
        </div>
      </section>
    </main>
  );
}
