import { useEffect } from "react";

import { readAccessToken } from "../lib/auth";
import { navigate, usePathname } from "../lib/router";
import { isLocalRuntime } from "../lib/runtime-config";
import { AppShell } from "./AppShell";
import { AuthCallback, Marketing, Onboarding, SignInGate } from "./AuthScreens";
import { RoutePage } from "./routes";

function Redirect({ to }: { to: string }): null {
  useEffect(() => {
    navigate(to);
  }, [to]);
  return null;
}

export function App(): React.JSX.Element {
  const path = usePathname();
  const token = readAccessToken();
  const appRoute = path.startsWith("/app");
  if (path === "/auth/callback") return <AuthCallback />;
  if (!appRoute) return <Marketing />;
  if (!token) return <SignInGate />;
  if (path === "/app/onboarding") {
    // Local mode is single-tenant: the workspace is provisioned at boot, so
    // onboarding would create books the session can never reach.
    return isLocalRuntime() ? <Redirect to="/app/overview" /> : <Onboarding />;
  }
  return (
    <AppShell>
      <RoutePage path={path} />
    </AppShell>
  );
}
