import { cleanup, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace, resolveActiveWorkspace } from "../../lib/active-workspace";
import { accountingApi } from "../../lib/accounting-api";
import { MoneyPage } from "./MoneyPage";

const TENANT = "money-hub-tenant";
let client: QueryClient;
let activity: unknown[];

beforeEach(() => {
  activity = [];
  clearWorkspace();
  resolveActiveWorkspace({
    tenant_mappings: [{ tenant_id: TENANT }],
    active_tenant_context: TENANT,
  });
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "test",
    getTenantId: () => TENANT,
    fetchImpl: vi.fn(
      async () =>
        new Response(JSON.stringify({ ok: true, data: { items: [], next_cursor: null } }), {
          status: 200,
          headers: { "content-type": "application/json" },
        }),
    ),
  });
  vi.spyOn(accountingApi, "overview").mockImplementation(
    async () =>
      ({
        total_assets: "0.0000",
        receivables: "0.0000",
        payables: "0.0000",
        activity,
      }) as never,
  );
  client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
});

afterEach(() => {
  cleanup();
  client.clear();
  clearWorkspace();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

const mount = () =>
  render(
    <QueryClientProvider client={client}>
      <MoneyPage />
    </QueryClientProvider>,
  );

describe("Money hub", () => {
  it("keeps the balances and their links, and leaves the quick actions to the suggested row", async () => {
    mount();
    await screen.findByText("Customers owe you");
    expect(screen.getByRole("button", { name: /View accounts/ })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /View incoming/ })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /View outgoing/ })).toBeInTheDocument();
    for (const name of [
      "Record money received",
      "Prepare a payment",
      "Add a document",
      "View a report",
    ]) {
      expect(screen.queryByRole("button", { name })).toBeNull();
    }
  });

  it("shows no empty activity heading and no zero counters in an empty workspace", async () => {
    mount();
    await screen.findByText("Customers owe you");
    await waitFor(() => expect(screen.queryByText("Recent activity")).toBeNull());
    expect(screen.queryByText(/0 open/)).toBeNull();
    expect(screen.queryByText("No posted activity yet")).toBeNull();
  });
});
