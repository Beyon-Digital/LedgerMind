//! The setup screens' tests: the stand-in wired to the shared client. Not
//! shipped.

import { vi } from "vitest";
import { configureClientEnvironment } from "@finops/api-client";

import { OPEN_TENANT, emptyWorld, serve } from "../firm/testServer";
import { respondSetup, setupWorld, type SetupWorld } from "./standIn";

export { mount, onPhone, member, OPEN_TENANT } from "../firm/testServer";
export * from "./standIn";

/** A workspace with the generic chart and nothing else done. */
export function serveSetup(): SetupWorld {
  const world = setupWorld(serve(emptyWorld()));
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "test",
    getTenantId: () => OPEN_TENANT,
    fetchImpl: vi.fn((input: RequestInfo | URL, init?: RequestInit) =>
      respondSetup(world, input, init),
    ) as typeof fetch,
  });
  return world;
}

/** The commands sent, by operation, with what each carried. */
export function commands(
  world: SetupWorld,
): { operation: string; key: string; payload: unknown }[] {
  const root = "/api/v2/finance/commands/";
  return world.firm.calls
    .filter((call) => call.path.startsWith(root))
    .map((call) => ({
      operation: call.path.slice(root.length),
      key: String(call.body?.idempotency_key),
      payload: call.body?.payload,
    }));
}
