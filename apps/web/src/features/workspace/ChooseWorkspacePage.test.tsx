import { StrictMode } from "react";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import { activeTenantId, clearWorkspace } from "../../lib/active-workspace";
import { workspaceKeys } from "../../lib/query";
import { ChooseWorkspacePage } from "./ChooseWorkspacePage";

const TWO = [
  { tenant_id: "tenant-a", label: "tester", scopes: [] },
  { tenant_id: "tenant-b", label: "Jester one", scopes: [] },
];
let client: QueryClient;
let responses: Response[];

function reply(data: unknown, status = 200) {
  return new Response(JSON.stringify(data), {
    status,
    headers: { "content-type": "application/json" },
  });
}

function tenants(mappings: unknown[]) {
  return reply({ tenant_mappings: mappings, active_tenant_context: "tenant-a" });
}

function mount() {
  // The app's own default cache lifetime, so the page's choice is what is tested.
  client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <StrictMode>
      <QueryClientProvider client={client}>
        <ChooseWorkspacePage />
      </QueryClientProvider>
    </StrictMode>,
  );
}

beforeEach(() => {
  localStorage.clear();
  clearWorkspace();
  responses = [];
  window.history.replaceState({}, "", "/app/choose-workspace");
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "test",
    getTenantId: () => null,
    fetchImpl: vi.fn(async () => responses.shift() ?? tenants(TWO)) as typeof fetch,
  });
});
afterEach(() => {
  cleanup();
  client?.clear();
  clearWorkspace();
  resetClientEnvironment();
});

describe("ChooseWorkspacePage", () => {
  it("lists existing workspaces and waits for a choice", async () => {
    mount();
    expect(screen.getByRole("status")).toHaveAccessibleName("Loading your workspaces");
    expect(await screen.findByRole("button", { name: "tester" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Jester one" })).toBeVisible();
    expect(window.location.pathname).toBe("/app/choose-workspace");
  });

  it("opens the workspace that was picked, not the first one", async () => {
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("button", { name: "Jester one" }));
    expect(activeTenantId()).toBe("tenant-b");
    expect(window.location.pathname).toBe("/app/home");
  });

  it("offers a new workspace as a separate choice", async () => {
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("button", { name: "Create a new workspace" }));
    expect(window.location.pathname).toBe("/app/onboarding");
  });

  it("sends an account with no workspace straight to onboarding", async () => {
    responses = [tenants([]), tenants([])];
    mount();
    await waitFor(() => expect(window.location.pathname).toBe("/app/onboarding"));
  });

  it("keeps a failed load apart from having no workspace, and retries", async () => {
    const user = userEvent.setup();
    responses = [reply({}, 500), reply({}, 500)];
    mount();
    expect(await screen.findByRole("alert")).toHaveTextContent("Your workspaces could not load.");
    expect(screen.getByRole("button", { name: "Sign out" })).toBeVisible();
    expect(window.location.pathname).toBe("/app/choose-workspace");
    responses = [];
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("button", { name: "tester" })).toBeVisible();
  });

  it("leaves no cached list behind, so a workspace created next is not missed", async () => {
    const view = mount();
    await screen.findByRole("button", { name: "tester" });
    view.unmount();
    await waitFor(() => expect(client.getQueryData(workspaceKeys.tenants())).toBeUndefined());
  });
});
