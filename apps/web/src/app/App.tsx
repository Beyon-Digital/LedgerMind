import { useEffect, useSyncExternalStore } from "react";

import { ChooseWorkspacePage } from "../features/workspace/ChooseWorkspacePage";
import { readAccessToken } from "../lib/auth";
import { subscribeSession } from "../lib/auth-session";
import { replace, usePathname } from "../lib/router";
import { isLocalRuntime } from "../lib/runtime-config";
import { AppShell } from "./AppShell";
import { WorkspaceGate } from "../features/workspace/WorkspaceGate";
import {
  AuthCallback,
  Marketing,
  Onboarding,
  SignInGate,
  SignInPage,
  VerifyCodePage,
  WelcomePage,
} from "./AuthScreens";
import { PageBoundary } from "./ErrorBoundary";
import { RoutePage } from "./routes";

function Redirect({ to }: { to: string }): null {
  // Replaced, not pushed: Back must not land on an address that sends it on again.
  useEffect(() => {
    replace(to);
  }, [to]);
  return null;
}

export function App(): React.JSX.Element {
  const path = usePathname();
  const token = useSyncExternalStore(subscribeSession, readAccessToken, () => null);
  const appRoute = path.startsWith("/app");
  if (path === "/auth/callback") return <AuthCallback />;
  // The desktop app opens on the site root. It has no public site: go to the
  // workspace, which shows sign-in when there is no session.
  if (!appRoute) return isLocalRuntime() ? <Redirect to="/app/home" /> : <Marketing />;
  // Shell-less auth surfaces — reachable only while signed out.
  if (!token) {
    if (path === "/app/sign-in") return <SignInPage />;
    if (path === "/app/verify-code") return <VerifyCodePage />;
    return <SignInGate />;
  }
  // The public site's buttons all point at sign-in, whoever presses them.
  if (path === "/app/sign-in") return <Redirect to="/app/choose-workspace" />;
  if (path === "/app/choose-workspace") {
    return isLocalRuntime() ? <Redirect to="/app/home" /> : <ChooseWorkspacePage />;
  }
  if (path === "/app/onboarding") {
    // Local mode is single-tenant: the workspace is provisioned at boot, so
    // onboarding would create books the session can never reach.
    return isLocalRuntime() ? <Redirect to="/app/home" /> : <Onboarding />;
  }
  if (path === "/app/welcome") return <WelcomePage />;
  const shell = (
    <AppShell>
      <PageBoundary>
        <RoutePage path={path} />
      </PageBoundary>
    </AppShell>
  );
  // The local runtime has one workspace and never names it.
  return isLocalRuntime() ? shell : <WorkspaceGate>{shell}</WorkspaceGate>;
}
