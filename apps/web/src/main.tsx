import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { QueryClientProvider } from "@tanstack/react-query";

import { App, AppBoundary } from "./app";
import { bindAdaptiveLearning } from "./lib/adaptive/observe";
import { bootstrapLocalSession } from "./lib/auth";
import { getValidAccessToken, hydrateSession, startSessionSync } from "./lib/auth-session";
import { bindWorkspaceCache, createAppQueryClient } from "./lib/query";
import { isLocalRuntime, loadRuntimeConfig } from "./lib/runtime-config";
import "@fontsource-variable/inter";
import "@fontsource-variable/jetbrains-mono";
import "./tailwind.css";
import "./styles.css";
import "./studio.css";
import "./spec-guard.css";
import "./mobile-nav.css";
import "./app-header.css";
import "./motion.css";

// The Vite data layer: ONE QueryClient for the app. Query keys are
// tenant-scoped (["lm", tenantId, domain, ...]) so a workspace switch can
// never serve another tenant's cached rows; bindWorkspaceCache cancels
// in-flight queries and drops all cached tenant data on switch/sign-out;
// invalidation is targeted per domain, never a global refresh-all.
const queryClient = createAppQueryClient();
bindWorkspaceCache(queryClient);
// Suggested actions learn from the same reads the screens make.
bindAdaptiveLearning(queryClient);

async function boot(): Promise<void> {
  await loadRuntimeConfig();
  await hydrateSession();
  startSessionSync();
  // Desktop/local runtime: mint the loopback session token up-front so the
  // SPA lands signed-in. Failure is non-fatal — the app surfaces a gate with
  // a retry affordance.
  if (isLocalRuntime()) {
    await bootstrapLocalSession().catch(() => undefined);
  } else if (window.location.pathname !== "/auth/callback") {
    await getValidAccessToken().catch(() => undefined);
  }
  createRoot(document.getElementById("root")!).render(
    <StrictMode>
      <AppBoundary>
        <QueryClientProvider client={queryClient}>
          <App />
        </QueryClientProvider>
      </AppBoundary>
    </StrictMode>,
  );
}

void boot();
