import { useEffect, useState, useSyncExternalStore } from "react";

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
import { Button as ActionButton, CompletionHero } from "@finops/ui/primitives";
import { commandIdempotencyKey, financeV2Api } from "@finops/api-client";
import {
  authConfigured,
  beginSignIn,
  signsInWithBrowser,
  bootstrapLocalSession,
  finishAuthCallback,
  rememberAuthReturnPath,
  consumeAuthReturnPath,
  readAccessToken,
  retrySignOut,
} from "../lib/auth";
import { pendingRevocations, sessionNotice, subscribeSession } from "../lib/auth-session";
import {
  EmailAuthUnavailable,
  devAuthAvailable,
  acceptToken,
  requestEmailCode,
  verifyEmailCode,
} from "../lib/email-auth";
import { Link, navigate } from "../lib/router";
import { isLocalRuntime } from "../lib/runtime-config";
import { activeWorkspace, onWorkspaceChange, selectWorkspace } from "../lib/active-workspace";
import { COUNTRIES, CURRENCIES, countryDefaults } from "./country-defaults";
import { siteUrl } from "./site-url";
import "./AuthScreens.css";

function AuthFrame({
  title,
  description,
  children,
}: {
  title: string;
  description?: string;
  children: React.ReactNode;
}): React.JSX.Element {
  return (
    <main className="lm-gate lm-auth-gate">
      <Surface tone="primary" radius="3xl" bordered elevation="none" className="lm-gate-card">
        <div className="lm-auth-brand">
          <LogoMark size={30} />
          <Text variant="smallMedium" color="primary">
            LedgerMind
          </Text>
        </div>
        <div className="lm-auth-heading">
          <Text as="h1" variant="title" color="primary">
            {title}
          </Text>
          {description ? (
            <Text variant="body" color="secondary" style={{ display: "block", marginTop: 8 }}>
              {description}
            </Text>
          ) : null}
        </div>
        {children}
      </Surface>
    </main>
  );
}

/** The product story lives on the public site, when this deployment names one. */
function SiteLink(): React.JSX.Element | null {
  const href = siteUrl();
  if (!href) return null;
  return (
    <a href={href} className="self-start py-1">
      <Text variant="small" color="accent">
        About LedgerMind
      </Text>
    </a>
  );
}

function useSignInAction(): { start: () => void; busy: boolean; error: string | null } {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const start = () => {
    if (busy) return;
    setBusy(true);
    setError(null);
    void beginSignIn()
      .then(() => {
        // The page stays: it goes on in the browser, and can be started again.
        if (signsInWithBrowser()) setBusy(false);
      })
      .catch((cause: unknown) => {
        setError(cause instanceof Error ? cause.message : "Sign-in could not start. Try again.");
        setBusy(false);
      });
  };
  return { start, busy, error };
}

function SessionRecovery(): React.JSX.Element | null {
  const notice = useSyncExternalStore(subscribeSession, sessionNotice, () => null);
  const pending = useSyncExternalStore(subscribeSession, pendingRevocations, () => false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  if (!notice && !pending && !error) return null;
  return (
    <>
      {notice || pending ? (
        <Notice tone="warning" title="Session status">
          {notice ?? "Secure sign-out still needs to finish with the identity service."}
        </Notice>
      ) : null}
      {pending ? (
        <Button
          variant="secondary"
          loading={busy}
          disabled={busy}
          onClick={() => {
            if (busy) return;
            setBusy(true);
            setError(null);
            void retrySignOut()
              .catch((cause: unknown) =>
                setError(
                  cause instanceof Error
                    ? cause.message
                    : "Secure sign-out could not finish. Try again.",
                ),
              )
              .finally(() => setBusy(false));
          }}
        >
          Retry secure sign-out
        </Button>
      ) : null}
      {error ? (
        <Notice tone="danger" title="Sign-out could not finish" role="alert">
          {error}
        </Notice>
      ) : null}
    </>
  );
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
      <AuthFrame title="Let’s reconnect your workspace.">
        <SessionRecovery />
        {connectionError ? (
          <Notice tone="warning" title="Connection unavailable" role="alert">
            {connectionError}
          </Notice>
        ) : null}
        <ActionButton
          variant="primary"
          pending={connecting}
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
          Retry connection
        </ActionButton>
      </AuthFrame>
    );
  }
  return (
    <AuthFrame title="Sign in to LedgerMind">
      <SessionRecovery />
      {authConfigured() ? (
        <ActionButton variant="primary" pending={signIn.busy} onClick={start}>
          Continue with single sign-on
        </ActionButton>
      ) : (
        <Notice tone="warning" title="Sign-in is unavailable">
          Ask your administrator to enable it.
        </Notice>
      )}
      {signIn.error ? (
        <Notice tone="danger" title="Sign-in didn’t start" role="alert">
          {signIn.error}
        </Notice>
      ) : null}
      {import.meta.env.DEV ? (
        <Link
          href="/app/sign-in"
          className="self-start"
          onClick={() => rememberAuthReturnPath(returnPath)}
        >
          <Text variant="small" color="accent">
            Development sign-in options
          </Text>
        </Link>
      ) : null}
      <SiteLink />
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
      description={error ?? undefined}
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
const ONBOARDING_PATH = "/app/onboarding";

/** Every way in: sign in, or start a workspace. The public site links here for
 * both. */
function SignInCard(): React.JSX.Element {
  const [email, setEmail] = useState("");
  const [sending, setSending] = useState(false);
  const [demoAvailable, setDemoAvailable] = useState<boolean | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [creating, setCreating] = useState(false);
  const signIn = useSignInAction();
  const start = (create: boolean) => {
    // The return path the sign-in gate keeps for the setup address, so a new
    // account reaches setup and one with workspaces chooses between them.
    if (create) rememberAuthReturnPath(ONBOARDING_PATH);
    if (!authConfigured()) return navigate(ONBOARDING_PATH);
    setCreating(create);
    signIn.start();
  };
  useEffect(() => {
    let cancelled = false;
    if (!import.meta.env.DEV || isLocalRuntime()) {
      setDemoAvailable(false);
      return;
    }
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
  return (
    <AuthFrame title="Sign in to LedgerMind">
      <SessionRecovery />
      {authConfigured() ? (
        <ActionButton
          variant="primary"
          pending={signIn.busy && !creating}
          disabled={sending || (signIn.busy && creating)}
          onClick={() => start(false)}
        >
          Continue with single sign-on
        </ActionButton>
      ) : demoAvailable === false ? (
        <Notice tone="warning" title="Sign-in is unavailable">
          Ask your administrator to enable it.
        </Notice>
      ) : null}
      {authConfigured() || demoAvailable ? (
        <ActionButton
          pending={signIn.busy && creating}
          disabled={sending || (signIn.busy && !creating)}
          onClick={() => start(true)}
        >
          Create workspace
        </ActionButton>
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
            Any six digits work.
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
          <ActionButton type="submit" variant="secondary" pending={sending} disabled={signIn.busy}>
            Continue to development preview
          </ActionButton>
        </form>
      ) : null}
      <SiteLink />
    </AuthFrame>
  );
}

export function SignInPage(): React.JSX.Element {
  return isLocalRuntime() ? <SignInGate /> : <SignInCard />;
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
    if (!import.meta.env.DEV || isLocalRuntime()) {
      setDemoAvailable(false);
      return;
    }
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
      navigate(consumeAuthReturnPath("/app/home"));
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
      description={`Signing in as ${email || "your email"}.`}
    >
      {demoAvailable ? (
        <form className="lm-form" onSubmit={submit}>
          <FormField label="Development code" hint="Enter any six digits.">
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
          <ActionButton type="submit" variant="primary" pending={busy} disabled={code.length !== 6}>
            Open development workspace
          </ActionButton>
        </form>
      ) : demoAvailable === false ? (
        <Notice tone="warning" title="Preview sign-in is unavailable">
          Use single sign-on.
        </Notice>
      ) : (
        <Spinner size={18} />
      )}
      <Link href="/app/sign-in" className="self-start">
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
  // Null until the person picks one: the country decides, and a picked value
  // stays when the country changes afterwards.
  const [pickedCurrency, setPickedCurrency] = useState<string | null>(null);
  const [pickedMonth, setPickedMonth] = useState<number | null>(null);
  const defaults = countryDefaults(country);
  const currency = pickedCurrency ?? defaults.currency;
  const fiscalMonth = pickedMonth ?? defaults.yearStartMonth;
  const [businessType, setBusinessType] = useState<"service" | "retail">("service");
  const [phase, setPhase] = useState<ProvisionPhase>("idle");
  const [error, setError] = useState<string | null>(null);
  const [operationId, setOperationId] = useState<string | null>(null);
  // A user who already has a workspace reached this screen from "Add workspace"
  // and needs a way back; a first-time user has nowhere to return to.
  const hasWorkspace = useSyncExternalStore(onWorkspaceChange, activeWorkspace) !== null;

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
        className="lm-gate-card lm-onboarding-card"
        style={{ maxWidth: 620 }}
      >
        <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
          <LogoMark size={28} />
          <Text as="h1" variant="title" color="primary">
            Set up your business
          </Text>
        </div>
        {phase === "provisioning" || phase === "offline" ? (
          <div className="lm-form">
            {phase === "offline" ? (
              <>
                <Notice tone="warning" title="We lost the connection" role="alert">
                  Saved. Reconnect to check progress.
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
                  Setting up…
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
                  {COUNTRIES.map((option) => (
                    <option key={option.code} value={option.code}>
                      {option.name}
                    </option>
                  ))}
                </Select>
              </FormField>
              <FormField label="Base currency">
                <Select
                  value={currency}
                  onChange={(e) => setPickedCurrency(e.currentTarget.value)}
                  aria-label="Base currency"
                >
                  {CURRENCIES.map((option) => (
                    <option key={option.code} value={option.code}>
                      {option.code} · {option.name}
                    </option>
                  ))}
                </Select>
              </FormField>
            </div>
            <FormField label="Financial year starts">
              <Select
                value={String(fiscalMonth)}
                onChange={(e) => setPickedMonth(Number(e.currentTarget.value))}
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
                  selected={businessType === "service"}
                  onClick={() => setBusinessType("service")}
                />
                <Choice
                  title="Products"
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
            <ActionButton
              type="submit"
              variant="primary"
              pending={busy}
              disabled={name.trim().length === 0}
            >
              Create workspace
            </ActionButton>
            {hasWorkspace ? (
              <Button
                type="button"
                variant="ghost"
                disabled={busy}
                onClick={() => navigate("/app/home")}
              >
                Cancel
              </Button>
            ) : null}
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
    <main className="lm-gate lm-auth-gate">
      <Surface
        tone="primary"
        radius="3xl"
        bordered
        elevation="lg"
        className="lm-gate-card lm-welcome-card"
      >
        <CompletionHero
          as="h1"
          title="Your workspace is ready"
          detail={workspaceName ?? undefined}
          primary={
            <ActionButton variant="primary" onClick={() => navigate("/app/home")}>
              Go to Home
            </ActionButton>
          }
        />
      </Surface>
    </main>
  );
}

// ---------------------------------------------------------------------------
// The web app's root address. The product story is on the public site, so this
// is only the way in: sign in, or start a workspace. The desktop app never
// shows it.
// ---------------------------------------------------------------------------

export function Marketing(): React.JSX.Element {
  const signedIn = useSyncExternalStore(subscribeSession, readAccessToken, () => null) !== null;
  if (!signedIn) return <SignInCard />;
  return (
    <AuthFrame title="Welcome back">
      <ActionButton variant="primary" onClick={() => navigate("/app/choose-workspace")}>
        Open your workspace
      </ActionButton>
      <ActionButton onClick={() => navigate(ONBOARDING_PATH)}>Create workspace</ActionButton>
      <SiteLink />
    </AuthFrame>
  );
}
