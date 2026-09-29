import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";

import { App } from "./app";
import { bootstrapLocalSession } from "./lib/auth";
import { isLocalRuntime, loadRuntimeConfig } from "./lib/runtime-config";
import "./styles.css";

// The Vite data layer: one QueryClient for the app. Query keys are
// tenant-scoped (e.g. ["media", tenantId, epoch]) so a workspace switch can
// never serve another tenant's cached rows; invalidation is targeted per
// surface, never a global refresh-all.
const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      // Financial data must not render stale by default — every mount
      // refetches; focus refetch stays off to avoid surprise refreshes.
      staleTime: 0,
      retry: 1,
      refetchOnWindowFocus: false,
    },
  },
});

async function boot(): Promise<void> {
  await loadRuntimeConfig();
  // Desktop/local runtime: mint the loopback session token up-front so the
  // SPA lands signed-in. Failure is non-fatal — the app surfaces a gate with
  // a retry affordance.
  if (isLocalRuntime()) {
    await bootstrapLocalSession().catch(() => undefined);
  }
  createRoot(document.getElementById("root")!).render(
    <StrictMode>
      <QueryClientProvider client={queryClient}>
        <App />
      </QueryClientProvider>
    </StrictMode>,
  );
}

void boot();
