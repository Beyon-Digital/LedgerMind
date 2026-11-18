import { type ReactNode, useEffect, useRef, useState } from "react";

import { Button } from "@astryxdesign/core/Button";
import { Heading } from "@astryxdesign/core/Heading";
import { Spinner } from "@astryxdesign/core/Spinner";
import { Text } from "@astryxdesign/core/Text";

import { BrandMark } from "@/components/BrandMark";
import { ErrorNotice } from "@/components/Feedback";
import {
  AuthError,
  beginSignIn,
  completeSignIn,
  getAccessToken,
  isSignedOutCallback,
  takeUnconfirmedNotice,
} from "@/lib/auth";
import { notifyError } from "@/lib/notify";
import { navigate, useLocation } from "@/lib/router";

export const UNCONFIRMED_MESSAGE =
  "Signed out on this device. We could not confirm revocation with the server.";

/** Brand lockup above a single centred card: the frame of every auth screen. */
function AuthLayout({ children }: { children: ReactNode }) {
  return (
    <main className="auth-screen">
      <div className="auth-stack">
        <div className="auth-brand">
          <BrandMark />
          <div className="brand-name">
            <Text weight="semibold" size="lg">
              LedgerMind
            </Text>
            <Text type="supporting">Admin console</Text>
          </div>
        </div>
        <div className="auth-card">{children}</div>
      </div>
    </main>
  );
}

/** Heading plus supporting copy, with the heading focusable so screen readers land on it. */
function AuthCopy({ title, children }: { title: string; children?: ReactNode }) {
  return (
    <div className="auth-actions">
      <Heading level={1}>{title}</Heading>
      {children ? (
        <Text type="supporting" display="block">
          {children}
        </Text>
      ) : null}
    </div>
  );
}

/** Move keyboard focus to the screen's main action so Enter does the obvious thing. */
function useAutoFocus<T extends HTMLElement>() {
  const ref = useRef<T>(null);
  useEffect(() => {
    const target = ref.current?.querySelector<HTMLElement>("button, a[href]") ?? ref.current;
    target?.focus({ preventScroll: true });
  }, []);
  return ref;
}

function PrimaryAction({
  label,
  onClick,
  isLoading,
  variant = "primary",
}: {
  label: string;
  onClick: () => void;
  isLoading?: boolean;
  variant?: "primary" | "secondary";
}) {
  const ref = useAutoFocus<HTMLDivElement>();
  return (
    <div ref={ref}>
      <Button
        label={label}
        variant={variant}
        size="lg"
        width="100%"
        onClick={onClick}
        isLoading={isLoading}
      />
    </div>
  );
}

function useSignInStart() {
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | undefined>();
  const start = () => {
    setPending(true);
    setError(undefined);
    beginSignIn().catch((cause: unknown) => {
      setPending(false);
      setError(cause instanceof Error ? cause.message : "Could not start sign-in.");
    });
  };
  return { pending, error, start };
}

export function SignInScreen({ initialError }: { initialError?: string }) {
  const { pending, error, start } = useSignInStart();
  const shown = error ?? initialError;
  return (
    <AuthLayout>
      <AuthCopy title="Sign in">
        Use your platform administrator account to manage tenants, plans and AI providers.
      </AuthCopy>
      {shown ? <ErrorNotice error={new Error(shown)} title="Sign-in failed" /> : null}
      <div className="auth-actions">
        <PrimaryAction label="Sign in" onClick={start} isLoading={pending} />
        <Text type="supporting" className="auth-foot">
          Access is limited to platform administrators.
        </Text>
      </div>
    </AuthLayout>
  );
}

/** The session ended because the API rejected the token. Distinct from a deliberate sign-out. */
export function SessionExpiredScreen() {
  const { pending, error, start } = useSignInStart();
  return (
    <AuthLayout>
      <AuthCopy title="Your session expired">
        For your security the console signs you out when your access runs out. Sign in again to
        continue where you left off.
      </AuthCopy>
      {error ? <ErrorNotice error={new Error(error)} title="Sign-in failed" /> : null}
      <PrimaryAction label="Sign in again" onClick={start} isLoading={pending} />
    </AuthLayout>
  );
}

/** Shown after sign-out, here or in another tab, and when the end-session redirect returns. */
export function SignedOutScreen() {
  const { pending, error, start } = useSignInStart();
  useEffect(() => {
    if (takeUnconfirmedNotice()) notifyError(UNCONFIRMED_MESSAGE, "signout-unconfirmed");
  }, []);
  return (
    <AuthLayout>
      <AuthCopy title="You have been signed out">
        Your session on this device has ended and its access was revoked. Sign in again whenever you
        are ready.
      </AuthCopy>
      {error ? <ErrorNotice error={new Error(error)} title="Sign-in failed" /> : null}
      <PrimaryAction label="Sign in again" onClick={start} isLoading={pending} />
    </AuthLayout>
  );
}

export function SigningOutScreen() {
  return (
    <AuthLayout>
      <div className="auth-progress" role="status" aria-live="polite">
        <Spinner size="lg" aria-label="Signing you out" />
        <div className="auth-actions">
          <Heading level={1}>Signing you out</Heading>
          <Text type="supporting">Ending your session and revoking access.</Text>
        </div>
      </div>
    </AuthLayout>
  );
}

let callbackRun: { search: string; promise: Promise<void> } | null = null;

/** One exchange per callback URL, even if React mounts the effect twice. */
function runCallbackOnce(search: string): Promise<void> {
  if (callbackRun?.search === search) return callbackRun.promise;
  const promise = completeSignIn(search);
  callbackRun = { search, promise };
  return promise;
}

export function resetCallbackForTests(): void {
  callbackRun = null;
}

export function CallbackScreen() {
  const { search } = useLocation();
  const signedOutReturn = isSignedOutCallback(search);

  if (signedOutReturn) return <SignedOutReturn />;
  return <CompleteSignIn search={search} />;
}

/** `/auth/callback?state=signed-out`: only meaningful when no session is held in this tab. */
function SignedOutReturn() {
  const hasSession = getAccessToken() !== null;
  useEffect(() => {
    // A stray link must not claim a live session has ended.
    if (hasSession) navigate("/", { replace: true });
  }, [hasSession]);
  return hasSession ? null : <SignedOutScreen />;
}

function CompleteSignIn({ search }: { search: string }) {
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    runCallbackOnce(search).then(
      () => {
        if (active) navigate("/", { replace: true });
      },
      (cause: unknown) => {
        if (active) {
          setError(cause instanceof AuthError ? cause.message : "Sign-in could not be completed.");
        }
      },
    );
    return () => {
      active = false;
    };
  }, [search]);

  if (error) {
    return (
      <AuthLayout>
        <AuthCopy title="Sign-in failed" />
        <ErrorNotice error={new Error(error)} title="Could not finish signing in" />
        <PrimaryAction
          label="Start again"
          onClick={() => {
            callbackRun = null;
            navigate("/", { replace: true });
          }}
        />
      </AuthLayout>
    );
  }
  return (
    <AuthLayout>
      <div className="auth-progress" role="status" aria-live="polite">
        <Spinner size="lg" aria-label="Signing you in" />
        <div className="auth-actions">
          <Heading level={1}>Signing you in</Heading>
          <Text type="supporting">Completing sign-in with your identity provider.</Text>
        </div>
      </div>
    </AuthLayout>
  );
}

export function NotAdminScreen({ onSignOut }: { onSignOut: () => void }) {
  return (
    <AuthLayout>
      <AuthCopy title="Your account is not a platform administrator">
        You signed in successfully, but this account does not have the platform:admin permission.
        Ask an existing administrator for access, or sign out and use a different account.
      </AuthCopy>
      <PrimaryAction label="Sign out" onClick={onSignOut} />
    </AuthLayout>
  );
}

export function SessionErrorScreen({
  error,
  onRetry,
  onSignOut,
}: {
  error: unknown;
  onRetry: () => void;
  onSignOut: () => void;
}) {
  return (
    <AuthLayout>
      <AuthCopy title="Could not reach the admin API" />
      <ErrorNotice error={error} title="Checking your account failed" onRetry={onRetry} />
      <Button label="Sign out" variant="secondary" size="lg" width="100%" onClick={onSignOut} />
    </AuthLayout>
  );
}

export function LoadingScreen() {
  return (
    <AuthLayout>
      <div className="auth-progress" role="status" aria-live="polite">
        <Spinner size="lg" aria-label="Loading" />
        <div className="auth-actions">
          <Heading level={1}>Checking your account</Heading>
          <Text type="supporting">This takes a moment.</Text>
        </div>
      </div>
    </AuthLayout>
  );
}
