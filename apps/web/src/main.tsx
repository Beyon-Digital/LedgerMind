import { StrictMode } from "react";
import { createRoot } from "react-dom/client";

import { App } from "./app";
import { bootstrapLocalSession } from "./lib/auth";
import { isLocalRuntime, loadRuntimeConfig } from "./lib/runtime-config";
import "./styles.css";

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
      <App />
    </StrictMode>,
  );
}

void boot();
