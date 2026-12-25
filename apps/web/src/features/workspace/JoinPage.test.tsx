import { StrictMode } from "react";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import { activeTenantId, clearWorkspace, resolveActiveWorkspace } from "../../lib/active-workspace";
import { consumeAuthReturnPath, rememberAuthReturnPath } from "../../lib/auth";
import { JoinPage } from "./JoinPage";

const WORKSPACE = { id: "tenant-new", name: "Acme Traders", status: "ACTIVE" };
let client: QueryClient;
let accepts: string[];
let responses: Response[];
/** The firms the workspace's owner is told of; null refuses, as for anyone else. */
let firms: unknown[] | null;

function reply(data: unknown, status = 200) {
  return new Response(JSON.stringify(data), {
    status,
    headers: { "content-type": "application/json" },
  });
}

function mount() {
  client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  return render(
    <StrictMode>
      <QueryClientProvider client={client}>
        <JoinPage />
      </QueryClientProvider>
    </StrictMode>,
  );
}

beforeEach(() => {
  localStorage.clear();
  sessionStorage.clear();
  clearWorkspace();
  resolveActiveWorkspace({
    tenant_mappings: [{ tenant_id: "tenant-old" }],
    active_tenant_context: "tenant-old",
  });
  accepts = [];
  responses = [];
  firms = null;
  window.history.pushState({}, "", "/app/join?token=abc123");
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "test",
    getTenantId: () => "tenant-old",
    fetchImpl: vi.fn(async (input: RequestInfo | URL, init: RequestInit = {}) => {
      const path = new URL(String(input)).pathname;
      if (init.method === "POST" && path.startsWith("/auth/invitations/")) {
        accepts.push(path);
        return responses.shift() ?? reply(WORKSPACE);
      }
      if (path === "/api/v2/firm/workspaces/tenant-new/firms")
        return firms ? reply({ firms }) : reply({ error: { code: "FORBIDDEN" } }, 403);
      return reply({ tenant_mappings: [] });
    }) as typeof fetch,
  });
});
afterEach(() => {
  cleanup();
  client?.clear();
  clearWorkspace();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

describe("JoinPage", () => {
  it("accepts the token once (even under StrictMode) and offers to open the workspace", async () => {
    const user = userEvent.setup();
    mount();
    expect(screen.getByRole("status")).toHaveTextContent("Checking your invitation");
    expect(await screen.findByText("You’ve joined Acme Traders")).toBeVisible();
    expect(accepts).toEqual(["/auth/invitations/abc123/accept"]);
    // The spent token is out of the address bar.
    expect(window.location.search).toBe("");

    await user.click(screen.getByRole("button", { name: "Open workspace" }));
    expect(activeTenantId()).toBe("tenant-new");
    expect(window.location.pathname).toBe("/app/home");
    expect(accepts).toHaveLength(1);
  });

  it("tells a new owner that the firm's people now work under the firm", async () => {
    const firm = { firm_id: "f1", name: "Rao & Co", highest_role: "FINANCE_MANAGER", people: 2 };
    firms = [{ ...firm, direct: [] }];
    mount();
    expect(
      await screen.findByText(
        /The people of Rao & Co now work here under the firm, as Finance manager at most\./,
      ),
    ).toBeVisible();
    expect(screen.queryByText(/access of their own/)).toBeNull();
  });

  it("says nothing of a firm to somebody who is not an owner", async () => {
    mount();
    expect(await screen.findByText("You’ve joined Acme Traders")).toBeVisible();
    expect(screen.queryByText(/You’re an owner/)).toBeNull();
  });

  it("explains a used, expired or cancelled link and offers no retry", async () => {
    responses = [reply({ error: { code: "FORBIDDEN", message: "forbidden" } }, 403)];
    mount();
    expect(
      await screen.findByText(
        "This link has already been used, has expired or was cancelled. Ask the owner for a new one.",
      ),
    ).toBeVisible();
    expect(screen.queryByRole("button", { name: "Try again" })).not.toBeInTheDocument();
    expect(screen.queryByText(/You’ve joined/)).not.toBeInTheDocument();
    expect(accepts).toHaveLength(1);
  });

  it("says when the invitation cannot be found", async () => {
    responses = [reply({ error: { code: "NOT_FOUND", message: "not found" } }, 404)];
    mount();
    expect(await screen.findByText("We couldn't find that invitation.")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Try again" })).not.toBeInTheDocument();
  });

  it("retries after a server failure without losing the token", async () => {
    responses = [reply({ error: { code: "INTERNAL_ERROR", message: "boom" } }, 500)];
    const user = userEvent.setup();
    mount();
    expect(await screen.findByText("Something went wrong. Try again.")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText("You’ve joined Acme Traders")).toBeVisible();
    expect(accepts).toEqual(["/auth/invitations/abc123/accept", "/auth/invitations/abc123/accept"]);
  });

  it("does not call the server when the link has no token", async () => {
    window.history.pushState({}, "", "/app/join");
    mount();
    expect(await screen.findByText("This invitation link is incomplete")).toBeVisible();
    await waitFor(() => expect(accepts).toHaveLength(0));
  });
});

describe("token survives sign-in", () => {
  it("keeps the query string through the remembered return path", () => {
    rememberAuthReturnPath("/app/join?token=abc123");
    expect(consumeAuthReturnPath("/app/ask")).toBe("/app/join?token=abc123");
    // Consumed: nothing lingers in session storage.
    expect(consumeAuthReturnPath("/app/ask")).toBe("/app/ask");
  });
});
