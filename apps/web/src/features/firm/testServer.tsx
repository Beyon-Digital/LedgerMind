//! The firm screens' tests: the stand-in server wired to the shared client, and
//! a mount with its own query cache. Not shipped.

import { render } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { vi } from "vitest";
import { configureClientEnvironment } from "@finops/api-client";

// Loading this wires the app's own server. It comes first, so a page fetched
// later in a test cannot bring it in over the stand-in.
import "../../lib/accounting-api";
import { clearWorkspace, resolveActiveWorkspace } from "../../lib/active-workspace";
import { OPEN_TENANT, respond, type Call, type World } from "./standIn";

export * from "./standIn";

/** Install the stand-in server over `world`. The open workspace is
 * `OPEN_TENANT`. */
export function serve(world: World): World {
  clearWorkspace();
  resolveActiveWorkspace({
    tenant_mappings: world.tenants.length ? world.tenants : [{ tenant_id: OPEN_TENANT }],
    active_tenant_context: OPEN_TENANT,
  });
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "test",
    getTenantId: () => OPEN_TENANT,
    fetchImpl: vi.fn((input: RequestInfo | URL, init?: RequestInit) =>
      respond(world, input, init),
    ) as typeof fetch,
  });
  return world;
}

export function mount(node: React.ReactNode, path = "/app/firm"): QueryClient {
  window.history.pushState({}, "", path);
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false, gcTime: 0 }, mutations: { retry: false } },
  });
  render(<QueryClientProvider client={queryClient}>{node}</QueryClientProvider>);
  return queryClient;
}

/** The calls that changed something. */
export const writes = (world: World): Call[] => world.calls.filter((call) => call.method !== "GET");

/** A phone's width, for the layouts that change with it. */
export function onPhone(): () => void {
  const width = window.innerWidth;
  window.innerWidth = 375;
  return () => {
    window.innerWidth = width;
  };
}
