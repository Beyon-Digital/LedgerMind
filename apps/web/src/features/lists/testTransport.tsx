//! A stand-in server for the tests of the standard-layout screens: it records
//! what was asked and answers from the handler. Not shipped.

import { render } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { vi } from "vitest";
import { configureClientEnvironment } from "@finops/api-client";

import { clearWorkspace, resolveActiveWorkspace } from "../../lib/active-workspace";

export const TENANT = "layout-tenant";

export interface Call {
  method: string;
  /** The path after `/reads/` or `/commands/`, or the whole path. */
  name: string;
  url: URL;
  body: { idempotency_key?: string; payload?: Record<string, unknown> } | null;
}

export const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });

/** A read's envelope. */
export const data = (value: unknown) => json({ ok: true, data: value });
export const page = (items: unknown[], next_cursor: string | null = null) =>
  data({ items, next_cursor });

/** A command's receipt. */
export const receipt = (state: string, extra: Record<string, unknown> = {}) =>
  json({ ok: true, replayed: false, state, receipt: { state, ...extra }, effects: [] });
export const done = (result: Record<string, unknown> = {}) => receipt("SUCCEEDED", { result });

export function serve(handler: (call: Call) => Response | undefined): {
  calls: Call[];
  commands: (operation?: string) => Call[];
  reads: (name: string) => Call[];
} {
  const calls: Call[] = [];
  clearWorkspace();
  resolveActiveWorkspace({
    tenant_mappings: [{ tenant_id: TENANT }],
    active_tenant_context: TENANT,
  });
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "test",
    getTenantId: () => TENANT,
    fetchImpl: vi.fn(async (input: RequestInfo | URL, init: RequestInit = {}) => {
      const url = new URL(String(input));
      const call: Call = {
        method: init.method ?? "GET",
        name: url.pathname.replace(/^\/api\/v2\/finance\/(reads|commands)\//, ""),
        url,
        body: typeof init.body === "string" ? JSON.parse(init.body) : null,
      };
      calls.push(call);
      const answer = handler(call);
      if (answer) return answer;
      if (call.name === "context/active_primary_book") return data("book-1");
      if (url.pathname === "/api/v1/preferences") return json({ base_currency: "INR" });
      if (url.pathname.includes("/outcomes/"))
        return json({ found: false, status: "unknown_or_ambiguous" });
      return json({ error: { code: "NOT_FOUND", message: `no handler for ${call.name}` } }, 404);
    }) as typeof fetch,
  });
  return {
    calls,
    commands: (operation) =>
      calls.filter(
        (c) =>
          c.url.pathname.includes("/commands/") &&
          (operation === undefined || c.name === operation),
      ),
    reads: (name) => calls.filter((c) => c.name === name),
  };
}

export function mount(node: React.ReactNode): QueryClient {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false, gcTime: 0 }, mutations: { retry: false } },
  });
  render(<QueryClientProvider client={client}>{node}</QueryClientProvider>);
  return client;
}
