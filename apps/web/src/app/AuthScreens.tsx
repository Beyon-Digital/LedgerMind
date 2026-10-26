import { useEffect, useState } from "react";

import {
  Button,
  Choice,
  FormField,
  LogoMark,
  Illustration,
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
  finishAuthCallback,
  rememberAuthReturnPath,
  consumeAuthReturnPath,
} from "../lib/auth";
import {
  EmailAuthUnavailable,
  devAuthAvailable,
  acceptToken,
  requestEmailCode,
  verifyEmailCode,
} from "../lib/email-auth";
import { Link, navigate } from "../lib/router";
import { isLocalRuntime } from "../lib/runtime-config";
import { selectWorkspace } from "../lib/active-workspace";
import "./AuthScreens.css";

function AuthFrame({
  title,
  description,
  children,
}: {
  title: string;
  description: string;
  children: React.ReactNode;
}): React.JSX.Element {
  return (
    <main className="lm-gate lm-auth-gate">
      <Surface
        tone="primary"
        radius="3xl"
        bordered
        elevation="lg"
        className="lm-gate-card lm-auth-card"
      >
        <div className="lm-auth-brand">
          <LogoMark size={30} />
          <Text variant="smallMedium" color="primary">
            LedgerMind
          </Text>
        </div>
        <div className="lm-auth-art">
          <Illustration name="security" width={192} />
        </div>
        <div className="lm-auth-heading">
          <Text as="h1" variant="title" color="primary">
            {title}
          </Text>
          <Text variant="body" color="secondary" style={{ display: "block", marginTop: 8 }}>
            {description}
          </Text>
        </div>
        {children}
      </Surface>
    </main>
  );
}

function OverviewLink(): React.JSX.Element {
  return (
    <Link href="/">
      <Text variant="small" color="accent">
        Back to product overview
      </Text>
    </Link>
  );
}

function useSignInAction(): { start: () => void; busy: boolean; error: string | null } {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const start = () => {
    if (busy) return;
    setBusy(true);
    setError(null);
    void beginSignIn().catch((cause: unknown) => {
      setError(cause instanceof Error ? cause.message : "Sign-in could not start. Try again.");
      setBusy(false);
    });
  };
  return { start, busy, error };
}

export function SignInGate(): React.JSX.Element {
  const signIn = useSignInAction();
  const returnPath = `${window.location.pathname}${window.location.search}${window.location.hash}`;
  const [connecting, setConnecting] = useState(false);
  const [connectionError, setConnectionError] = useState<string | null>(null);
  const start = () => {
    rememberAuthReturnPath(returnPath);
    signIn.start();
  };
  if (isLocalRuntime()) {
    return (
      <AuthFrame
        title="Let’s reconnect your workspace."
        description="Your books are stored on this device. The local connection may still be starting."
      >
        {connectionError ? (
          <Notice tone="warning" title="Connection unavailable" role="alert">
            {connectionError}
          </Notice>
        ) : null}
        <Button
          loading={connecting}
          disabled={connecting}
          onClick={() => {
            setConnecting(true);
            setConnectionError(null);
            void bootstrapLocalSession()
              .then(() => window.location.reload())
              .catch(() => {
                setConnectionError(
                  "The workspace is still unavailable. Keep LedgerMind open for a moment, then retry. If this continues, reopen the app.",
                );
                setConnecting(false);
              });
          }}
        >
          {connecting ? "Connecting…" : "Retry connection"}
        </Button>
      </AuthFrame>
    );
  }
  return (
    <AuthFrame
      title="Welcome back to your books."
      description="Sign in securely to pick up where you left off."
    >
      {authConfigured() ? (
        <Button loading={signIn.busy} disabled={signIn.busy} onClick={start}>
          Continue with single sign-on
        </Button>
      ) : (
        <Notice tone="warning" title="Sign-in is unavailable">
          Ask your workspace administrator to enable single sign-on for this workspace.
        </Notice>
      )}
      {signIn.error ? (
        <Notice tone="danger" title="Sign-in didn’t start" role="alert">
          {signIn.error}
        </Notice>
      ) : null}
      {import.meta.env.DEV ? (
        <Link href="/app/sign-in" onClick={() => rememberAuthReturnPath(returnPath)}>
          <Text variant="small" color="accent">
            Development sign-in options
          </Text>
        </Link>
      ) : null}
      <Text variant="caption" color="tertiary">
        Your identity provider handles your credentials securely.
      </Text>
      <OverviewLink />
    </AuthFrame>
  );
}

export function AuthCallback(): React.JSX.Element {
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let cancelled = false;
    void finishAuthCallback()
      .then((destination) => {
        if (!cancelled) navigate(destination);
      })
      .catch((cause: unknown) => {
        if (!cancelled)
          setError(
            cause instanceof Error ? cause.message : "Sign-in could not be completed. Start again.",
          );
      });
    return () => {
      cancelled = true;
    };
  }, []);
  return (
    <AuthFrame
      title={error ? "Let’s try signing in again." : "Opening your workspace…"}
      description={error ?? "We’re finishing your secure connection. This usually takes a moment."}
    >
      {error ? (
        <Button onClick={() => navigate(isLocalRuntime() ? "/app/settings" : "/app/sign-in")}>
          {isLocalRuntime() ? "Back to settings" : "Back to sign-in"}
        </Button>
      ) : (
        <div className="lm-auth-status" role="status">
          <Spinner size={18} />
          <Text variant="small" color="secondary">
            Confirming your session
          </Text>
        </div>
      )}
    </AuthFrame>
  );
}

const PENDING_EMAIL_KEY = "ledgermind.pending_email";

export function SignInPage(): React.JSX.Element {
  const [email, setEmail] = useState("");
  const [sending, setSending] = useState(false);
  const [demoAvailable, setDemoAvailable] = useState<boolean | null>(null);
  const [error, setError] = useState<string | null>(null);
  const signIn = useSignInAction();
  useEffect(() => {
    let cancelled = false;
    void devAuthAvailable().then((available) => {
      if (!cancelled) setDemoAvailable(available);
    });
    return () => {
      cancelled = true;
    };
  }, []);
  const submit = async (event: React.FormEvent) => {
    event.preventDefault();
    if (sending) return;
    setSending(true);
    setError(null);
    try {
      const result = await requestEmailCode(email.trim());
      if (!result.delivered) {
        setError(result.reason ?? "Development sign-in is unavailable.");
        return;
      }
      sessionStorage.setItem(PENDING_EMAIL_KEY, email.trim());
      navigate("/app/verify-code");
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "Development sign-in could not start.");
    } finally {
      setSending(false);
    }
  };
  if (isLocalRuntime()) return <SignInGate />;
  return (
    <AuthFrame
      title="Sign in to LedgerMind"
      description="One secure connection to your workspace, documents, and team."
    >
      {authConfigured() ? (
        <Button loading={signIn.busy} disabled={signIn.busy || sending} onClick={signIn.start}>
          Continue with single sign-on
        </Button>
      ) : demoAvailable === false ? (
        <Notice tone="warning" title="Sign-in is unavailable">
          Ask your workspace administrator to enable single sign-on for this workspace.
        </Notice>
      ) : null}
      {signIn.error ? (
        <Notice tone="danger" title="Sign-in didn’t start" role="alert">
          {signIn.error}
        </Notice>
      ) : null}
      {demoAvailable === null ? (
        <div className="lm-auth-status" role="status">
          <Spinner size={16} />
          <Text variant="small" color="secondary">
            Checking sign-in options
          </Text>
        </div>
      ) : null}
      {demoAvailable ? (
        <form className="lm-form lm-auth-demo" onSubmit={submit}>
          <Notice tone="info" title="Development preview">
            No email is sent. Use a work email and any six digits to open the development workspace.
          </Notice>
          <FormField label="Work email">
            <TextField
              required
              type="email"
              inputMode="email"
              autoComplete="email"
              value={email}
              onChange={(e) => setEmail(e.currentTarget.value)}
              placeholder="you@company.com"
              aria-label="Work email"
            />
          </FormField>
          {error ? (
            <Notice tone="danger" title="Development sign-in" role="alert">
              {error}
            </Notice>
          ) : null}
          <Button
            type="submit"
            variant="secondary"
            loading={sending}
            disabled={sending || signIn.busy}
          >
            {sending ? "Opening preview…" : "Continue to development preview"}
          </Button>
        </form>
      ) : null}
      <Text variant="caption" color="tertiary">
        Your identity provider handles your credentials securely.
      </Text>
      <OverviewLink />
    </AuthFrame>
  );
}

export function VerifyCodePage(): React.JSX.Element {
  const [email] = useState(() => sessionStorage.getItem(PENDING_EMAIL_KEY) ?? "");
  const [code, setCode] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [demoAvailable, setDemoAvailable] = useState<boolean | null>(null);
  useEffect(() => {
    if (!email) {
      navigate("/app/sign-in");
      return;
    }
    let cancelled = false;
    void devAuthAvailable().then((available) => {
      if (!cancelled) setDemoAvailable(available);
    });
    return () => {
      cancelled = true;
    };
  }, [email]);
  const submit = async (event: React.FormEvent) => {
    event.preventDefault();
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      const { token } = await verifyEmailCode(email, code.trim());
      acceptToken(token);
      sessionStorage.removeItem(PENDING_EMAIL_KEY);
      navigate(consumeAuthReturnPath("/app/ask"));
    } catch (cause) {
      setError(
        cause instanceof EmailAuthUnavailable
          ? cause.reason
          : cause instanceof Error
            ? cause.message
            : "Development sign-in failed.",
      );
      setBusy(false);
    }
  };
  return (
    <AuthFrame
      title="Open the development workspace"
      description={`This preview uses ${email || "your email"}. No verification email is sent.`}
    >
      {demoAvailable ? (
        <form className="lm-form" onSubmit={submit}>
          <FormField
            label="Development code"
            hint="Enter any six digits. This option is only available in development."
          >
            <TextField
              required
              inputMode="numeric"
              autoComplete="off"
              pattern="\d{6}"
              maxLength={6}
              value={code}
              onChange={(e) => setCode(e.currentTarget.value.replaceAll(/\D/g, "").slice(0, 6))}
              placeholder="000000"
              aria-label="Development code"
              autoFocus
              style={{ letterSpacing: "0.4em", textAlign: "center" }}
            />
          </FormField>
          {error ? (
            <Notice tone="danger" title="Sign-in failed" role="alert">
              {error}
            </Notice>
          ) : null}
          <Button type="submit" loading={busy} disabled={busy || code.length !== 6}>
            {busy ? "Opening workspace…" : "Open development workspace"}
          </Button>
        </form>
      ) : demoAvailable === false ? (
        <Notice tone="warning" title="Preview sign-in is unavailable">
          Use single sign-on to connect to this workspace.
        </Notice>
      ) : (
        <Spinner size={18} />
      )}
      <Link href="/app/sign-in">
        <Text variant="small" color="accent">
          Back to sign-in options
        </Text>
      </Link>
    </AuthFrame>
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

type ProvisionPhase = "idle" | "submitting" | "provisioning" | "offline" | "done" | "failed";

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
    let timer: ReturnType<typeof setTimeout> | undefined;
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
        timer = setTimeout(() => void poll(), 1200);
      } catch (e) {
        if (!cancelled) {
          setPhase("offline");
          setError(e instanceof Error ? e.message : "Provisioning failed.");
        }
      }
    };
    void poll();
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [operationId, phase]);

  const submit = async (event: React.FormEvent) => {
    event.preventDefault();
    setPhase("submitting");
    setError(null);
    try {
      const payload = {
        organization: { kind: "new" as const, name: name.trim() },
        entity_display_name: name.trim(),
        preferences: {
          base_currency: currency,
          country,
          fiscal_year_start_month: fiscalMonth,
          business_type: businessType,
        },
        accounting_timezone: Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC",
      };
      const op = await financeV2Api.provisionCompany(
        payload,
        commandIdempotencyKey("meta.provision_company", payload),
      );
      setOperationId(op.id);
      setPhase(op.state === "ACTIVE" ? "done" : op.state === "FAILED" ? "failed" : "provisioning");
      if (op.state === "FAILED")
        setError(
          [op.failure_code, op.failure_detail].filter(Boolean).join(" — ") ||
            "Provisioning failed.",
        );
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
    <main className="lm-gate lm-auth-gate">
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
          <Text variant="smallMedium" color="secondary">
            Set up your business
          </Text>
        </div>
        <div className="lm-auth-art">
          <Illustration name="welcome" width={160} />
        </div>
        <div>
          <Text as="h1" variant="title" color="primary">
            Tell us about the business.
          </Text>
          <Text variant="body" color="secondary" style={{ display: "block", marginTop: 8 }}>
            We&apos;ll create a clean chart of accounts and keep these choices editable as you grow.
          </Text>
        </div>
        {phase === "provisioning" || phase === "offline" ? (
          <div className="lm-form">
            {phase === "offline" ? (
              <>
                <Notice tone="warning" title="We lost the connection" role="alert">
                  Your setup request is saved. Reconnect to check its progress without creating
                  another workspace.
                </Notice>
                <Button
                  onClick={() => {
                    setError(null);
                    setPhase("provisioning");
                  }}
                >
                  Check setup progress
                </Button>
              </>
            ) : (
              <div className="lm-auth-status" role="status">
                <Spinner size={18} />
                <Text variant="body" color="secondary">
                  Preparing your workspace, books, and chart of accounts.
                </Text>
              </div>
            )}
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
            <div role="group" aria-label="What does the business sell?">
              <Text
                variant="smallMedium"
                color="secondary"
                style={{ display: "block", marginBottom: 8 }}
              >
                What does the business sell?
              </Text>
              <div
                className="lm-onboarding-choices"
                style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 10 }}
              >
                <Choice
                  title="Services"
                  subtitle="Projects, retainers, consulting"
                  selected={businessType === "service"}
                  onClick={() => setBusinessType("service")}
                />
                <Choice
                  title="Products"
                  subtitle="Stock, sales, and inventory"
                  selected={businessType === "retail"}
                  onClick={() => setBusinessType("retail")}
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
        <div className="lm-auth-art">
          <Illustration name="success" width={176} />
        </div>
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
        <Button onClick={() => navigate("/app/ask")}>Open Copilot</Button>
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
          <Link href="/app/sign-in">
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
