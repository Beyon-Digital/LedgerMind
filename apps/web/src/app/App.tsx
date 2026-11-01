import { useEffect, useSyncExternalStore } from "react";

import { readAccessToken } from "../lib/auth";
import { subscribeSession } from "../lib/auth-session";
import { navigate, usePathname } from "../lib/router";
import { isLocalRuntime } from "../lib/runtime-config";
import { AppShell } from "./AppShell";
import {
  AuthCallback,
  Marketing,
  Onboarding,
  SignInGate,
  SignInPage,
  VerifyCodePage,
  WelcomePage,
} from "./AuthScreens";
import { RoutePage } from "./routes";

function Redirect({ to }: { to: string }): null {
  useEffect(() => {
    navigate(to);
  }, [to]);
  return null;
}

export function App(): React.JSX.Element {
  const path = usePathname();
  const token = useSyncExternalStore(subscribeSession, readAccessToken, () => null);
  const appRoute = path.startsWith("/app");
  if (path === "/auth/callback") return <AuthCallback />;
  if (!appRoute) return <Marketing />;
  // Shell-less auth surfaces — reachable only while signed out.
  if (!token) {
    if (path === "/app/sign-in") return <SignInPage />;
    if (path === "/app/verify-code") return <VerifyCodePage />;
    return <SignInGate />;
  }
  if (path === "/app/onboarding") {
    // Local mode is single-tenant: the workspace is provisioned at boot, so
    // onboarding would create books the session can never reach.
    return isLocalRuntime() ? <Redirect to="/app/ask" /> : <Onboarding />;
  }
  if (path === "/app/welcome") return <WelcomePage />;
  return (
    <AppShell>
      <RoutePage path={path} />
    </AppShell>
  );
}
