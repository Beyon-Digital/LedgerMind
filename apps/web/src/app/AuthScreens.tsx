import { useEffect, useState } from "react";

import {
  Button,
  Choice,
  FormField,
  LogoMark,
  Notice,
  Select,
  Spinner,
  Surface,
  Text,
  TextField,
} from "@finops/ui";
import { commandIdempotencyKey, financeV2Api } from "@finops/api-client";
import {
  authConfigured,
  beginSignIn,
  bootstrapLocalSession,
  completeCloudConnect,
  consumeAuthIntent,
  consumeCallback,
  exchangeCallback,
} from "../lib/auth";
import {
  EmailAuthUnavailable,
  acceptToken,
  requestEmailCode,
  verifyEmailCode,
} from "../lib/email-auth";
import { Link, navigate } from "../lib/router";
import { isLocalRuntime } from "../lib/runtime-config";
import { selectWorkspace } from "../lib/active-workspace";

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
          <>
            <Button onClick={start}>Sign in securely</Button>
            <Link href="/app/sign-in">
              <Text variant="small" color="accent">
                Sign in with an email code
              </Text>
            </Link>
          </>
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

// ---------------------------------------------------------------------------
// screen.sign-in — email-first sign in (UX v2.0.1 lifecycle lane).
// The email-code path runs through the `email-auth` transport seam: real
// against the dev issuer, honestly unavailable elsewhere. Single sign-on
// stays the production path.
// ---------------------------------------------------------------------------

const PENDING_EMAIL_KEY = "ledgermind.pending_email";

export function SignInPage(): React.JSX.Element {
  const [email, setEmail] = useState("");
  const [state, setState] = useState<"idle" | "sending">("idle");
  const [error, setError] = useState<string | null>(null);

  const submit = async (event: React.FormEvent) => {
    event.preventDefault();
    setState("sending");
    setError(null);
    try {
      const result = await requestEmailCode(email.trim());
      if (!result.delivered) {
        setError(result.reason ?? "Email sign-in is unavailable.");
        return;
      }
      sessionStorage.setItem(PENDING_EMAIL_KEY, email.trim());
      navigate("/app/verify-code");
    } catch (e) {
      setError(e instanceof Error ? e.message : "Could not send the code.");
    } finally {
      setState("idle");
    }
  };

  return (
    <main className="lm-gate">
      <Surface tone="primary" radius="3xl" bordered elevation="lg" className="lm-gate-card">
        <LogoMark />
        <div>
          <Text as="h1" variant="title" color="primary">
            Sign in to LedgerMind
          </Text>
          <Text variant="body" color="secondary" style={{ display: "block", marginTop: 8 }}>
            Enter your work email — we&apos;ll send a one-time code.
          </Text>
        </div>
        <form className="lm-form" onSubmit={submit}>
          <TextField
            required
            type="email"
            inputMode="email"
            autoComplete="email"
            value={email}
            onChange={(e) => setEmail(e.currentTarget.value)}
            placeholder="you@company.com"
            aria-label="Email"
            autoFocus
          />
          {error ? (
            <Notice tone="warning" title="Email sign-in">
              {error}
            </Notice>
          ) : null}
          <Button type="submit" loading={state === "sending"}>
            {state === "sending" ? "Sending code…" : "Continue with email"}
          </Button>
        </form>
        {authConfigured() ? (
          <Button variant="secondary" onClick={() => void beginSignIn()}>
            Continue with single sign-on
          </Button>
        ) : null}
        <Link href="/">
          <Text variant="small" color="accent">
            Back to product overview
          </Text>
        </Link>
      </Surface>
    </main>
  );
}

// ---------------------------------------------------------------------------
// screen.verify-code — the one-time code entry.
// ---------------------------------------------------------------------------

export function VerifyCodePage(): React.JSX.Element {
  const [email] = useState(() => sessionStorage.getItem(PENDING_EMAIL_KEY) ?? "");
  const [code, setCode] = useState("");
  const [state, setState] = useState<"idle" | "verifying" | "resending">("idle");
  const [error, setError] = useState<string | null>(null);
  const [resent, setResent] = useState(false);

  useEffect(() => {
    if (!email) navigate("/app/sign-in");
  }, [email]);

  const submit = async (event: React.FormEvent) => {
    event.preventDefault();
    setState("verifying");
    setError(null);
    try {
      const { token } = await verifyEmailCode(email, code.trim());
      acceptToken(token);
      sessionStorage.removeItem(PENDING_EMAIL_KEY);
      navigate("/app/home");
    } catch (e) {
      setError(
        e instanceof EmailAuthUnavailable
          ? e.reason
          : e instanceof Error
            ? e.message
            : "The code could not be verified.",
      );
      setState("idle");
    }
  };

  return (
    <main className="lm-gate">
      <Surface tone="primary" radius="3xl" bordered elevation="lg" className="lm-gate-card">
        <LogoMark />
        <div>
          <Text as="h1" variant="title" color="primary">
            Check your email
          </Text>
          <Text variant="body" color="secondary" style={{ display: "block", marginTop: 8 }}>
            We sent a 6-digit code to {email || "your email"} — enter it below to sign in.
          </Text>
        </div>
        <form className="lm-form" onSubmit={submit}>
          <TextField
            required
            inputMode="numeric"
            autoComplete="one-time-code"
            pattern="\d{6}"
            maxLength={6}
            value={code}
            onChange={(e) => setCode(e.currentTarget.value.replaceAll(/\D/g, "").slice(0, 6))}
            placeholder="000000"
            aria-label="One-time code"
            autoFocus
            style={{ letterSpacing: "0.4em", textAlign: "center" }}
          />
          {error ? (
            <Notice tone="danger" title="Verification failed">
              {error}
            </Notice>
          ) : null}
          {resent ? (
            <Notice tone="positive" title="Code resent">
              A fresh code is on its way to {email}.
            </Notice>
          ) : null}
          <Button type="submit" loading={state === "verifying"}>
            {state === "verifying" ? "Verifying…" : "Verify and sign in"}
          </Button>
        </form>
        <div style={{ display: "flex", gap: 14, flexWrap: "wrap" }}>
          <Button
            variant="ghost"
            size="sm"
            loading={state === "resending"}
            onClick={() => {
              setState("resending");
              setResent(false);
              void requestEmailCode(email)
                .then((r) => {
                  setResent(r.delivered);
                  if (!r.delivered) setError(r.reason ?? "Could not resend the code.");
                })
                .finally(() => setState("idle"));
            }}
          >
            Resend code
          </Button>
          <Link href="/app/sign-in">
            <Text variant="small" color="accent">
              Use a different email
            </Text>
          </Link>
        </div>
      </Surface>
    </main>
  );
}

// ---------------------------------------------------------------------------
// screen.onboarding — "Set up your business" → meta.provision_company.
// Provisioning is an async operation: submit → poll the operation → ACTIVE
// lands on screen.welcome; FAILED renders the server's failure code verbatim.
// ---------------------------------------------------------------------------

const MONTHS = [
  "January",
  "February",
  "March",
  "April",
  "May",
  "June",
  "July",
  "August",
  "September",
  "October",
  "November",
  "December",
] as const;

type ProvisionPhase = "idle" | "submitting" | "provisioning" | "done" | "failed";

export function Onboarding(): React.JSX.Element {
  const [name, setName] = useState("");
  const [country, setCountry] = useState("IN");
  const [currency, setCurrency] = useState("INR");
  const [fiscalMonth, setFiscalMonth] = useState(1);
  const [businessType, setBusinessType] = useState<"service" | "retail">("service");
  const [phase, setPhase] = useState<ProvisionPhase>("idle");
  const [error, setError] = useState<string | null>(null);
  const [operationId, setOperationId] = useState<string | null>(null);

  // Poll the provisioning operation until it settles; a FAILED operation
  // carries failure_code/failure_detail — show them, never a fake success.
  useEffect(() => {
    if (!operationId || phase !== "provisioning") return;
    let cancelled = false;
    const poll = async () => {
      try {
        const op = await financeV2Api.provisioningOperation(operationId);
        if (cancelled) return;
        if (op.state === "ACTIVE") {
          setPhase("done");
          // The session's token context doesn't follow provisioning — bind
          // the active workspace to the new tenant before landing on welcome.
          if (op.result_tenant_id) selectWorkspace(op.result_tenant_id);
          navigate("/app/welcome");
          return;
        }
        if (op.state === "FAILED") {
          setPhase("failed");
          setError(
            [op.failure_code, op.failure_detail].filter(Boolean).join(" — ") ||
              "Provisioning failed.",
          );
          return;
        }
        setTimeout(() => void poll(), 1200);
      } catch (e) {
        if (!cancelled) {
          setPhase("failed");
          setError(e instanceof Error ? e.message : "Provisioning failed.");
        }
      }
    };
    void poll();
    return () => {
      cancelled = true;
    };
  }, [operationId, phase]);

  const submit = async (event: React.FormEvent) => {
    event.preventDefault();
    setPhase("submitting");
    setError(null);
    try {
      const op = await financeV2Api.provisionCompany(
        {
          organization: { kind: "new", name },
          entity_display_name: name,
          preferences: {
            base_currency: currency,
            country,
            fiscal_year_start_month: fiscalMonth,
            business_type: businessType,
          },
          accounting_timezone: Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC",
        },
        commandIdempotencyKey("meta.provision_company", { name, currency, country }),
      );
      setOperationId(op.id);
      setPhase(op.state === "ACTIVE" ? "done" : "provisioning");
      if (op.state === "ACTIVE") {
        if (op.result_tenant_id) selectWorkspace(op.result_tenant_id);
        navigate("/app/welcome");
      }
    } catch (requestError) {
      setPhase("failed");
      setError(
        requestError instanceof Error ? requestError.message : "Workspace could not be created.",
      );
    }
  };

  const busy = phase === "submitting" || phase === "provisioning";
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
            Set up your business
          </Text>
        </div>
        <div>
          <Text as="h1" variant="title" color="primary">
            Tell us about the business.
          </Text>
          <Text variant="body" color="secondary" style={{ display: "block", marginTop: 8 }}>
            We&apos;ll create a clean chart of accounts and keep these choices editable as you grow.
          </Text>
        </div>
        {phase === "provisioning" ? (
          <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
            <Spinner size={18} />
            <Text variant="body" color="secondary">
              Provisioning your workspace — books, taxes, and the chart are being prepared.
            </Text>
          </div>
        ) : (
          <form className="lm-form" onSubmit={submit}>
            <FormField label="Business or workspace name">
              <TextField
                required
                value={name}
                onChange={(e) => setName(e.currentTarget.value)}
                placeholder="Aster Studio"
                aria-label="Business name"
                autoFocus
              />
            </FormField>
            <div className="lm-form-grid">
              <FormField label="Country">
                <Select
                  value={country}
                  onChange={(e) => setCountry(e.currentTarget.value)}
                  aria-label="Country"
                >
                  <option value="IN">India</option>
                  <option value="US">United States</option>
                  <option value="GB">United Kingdom</option>
                  <option value="AU">Australia</option>
                  <option value="AE">United Arab Emirates</option>
                  <option value="SG">Singapore</option>
                </Select>
              </FormField>
              <FormField label="Base currency">
                <Select
                  value={currency}
                  onChange={(e) => setCurrency(e.currentTarget.value)}
                  aria-label="Base currency"
                >
                  <option value="INR">INR · Indian rupee</option>
                  <option value="USD">USD · US dollar</option>
                  <option value="EUR">EUR · Euro</option>
                  <option value="GBP">GBP · Pound sterling</option>
                  <option value="AED">AED · UAE dirham</option>
                  <option value="SGD">SGD · Singapore dollar</option>
                </Select>
              </FormField>
            </div>
            <FormField label="Financial year starts">
              <Select
                value={String(fiscalMonth)}
                onChange={(e) => setFiscalMonth(Number(e.currentTarget.value))}
                aria-label="Financial year start month"
              >
                {MONTHS.map((label, index) => (
                  <option key={label} value={index + 1}>
                    {label}
                  </option>
                ))}
              </Select>
            </FormField>
            <div role="radiogroup" aria-label="What does the business sell?">
              <Text
                variant="smallMedium"
                color="secondary"
                style={{ display: "block", marginBottom: 8 }}
              >
                What does the business sell?
              </Text>
              <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 10 }}>
                <Choice
                  title="Services"
                  subtitle="Projects, retainers, consulting"
                  selected={businessType === "service"}
                  onClick={() => setBusinessType("service")}
                  aria-checked={businessType === "service"}
                />
                <Choice
                  title="Products"
                  subtitle="Stock, sales, and inventory"
                  selected={businessType === "retail"}
                  onClick={() => setBusinessType("retail")}
                  aria-checked={businessType === "retail"}
                />
              </div>
            </div>
            {error ? (
              <Notice tone="danger" title="Setup didn't finish" role="alert">
                {error}
              </Notice>
            ) : null}
            <Button type="submit" loading={busy} disabled={name.trim().length === 0}>
              {busy ? "Creating workspace…" : "Create workspace"}
            </Button>
            <Text variant="caption" color="tertiary">
              You can invite your team after setup.
            </Text>
          </form>
        )}
      </Surface>
    </main>
  );
}

// ---------------------------------------------------------------------------
// screen.welcome — "Your workspace is ready."
// ---------------------------------------------------------------------------

export function WelcomePage(): React.JSX.Element {
  const [workspaceName, setWorkspaceName] = useState<string | null>(null);
  useEffect(() => {
    let cancelled = false;
    void financeV2Api
      .entity()
      .then((entity) => {
        if (!cancelled) setWorkspaceName(entity.display_name ?? null);
      })
      .catch(() => undefined);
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
            Your workspace is ready.
          </Text>
          <Text variant="body" color="secondary" style={{ display: "block", marginTop: 8 }}>
            {workspaceName
              ? `${workspaceName} has its own books, taxes, and a clean chart — the opening balances stay untouched until you record them.`
              : "Your workspace has its own books, taxes, and a clean chart — the opening balances stay untouched until you record them."}
          </Text>
        </div>
        <Button onClick={() => navigate("/app/home")}>Go to your books</Button>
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
