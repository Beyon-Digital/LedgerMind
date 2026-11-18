import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import { UNCONFIRMED_MESSAGE } from "./AuthScreens";

import { getAccessToken } from "@/lib/auth";
import { createFakeBackend } from "@/test/fake-backend";
import { renderApp } from "@/test/render";

describe("auth gate", () => {
  it("shows the sign-in screen without a token and never calls the API", async () => {
    const { fetchSpy } = renderApp({ token: null });
    expect(await screen.findByRole("button", { name: "Sign in" })).toBeInTheDocument();
    expect(fetchSpy).not.toHaveBeenCalled();
  });

  it("shows a clear screen, not a generic error, when /me returns 403", async () => {
    const backend = createFakeBackend({ scopes: ["openid"] });
    renderApp({ backend });
    expect(
      await screen.findByRole("heading", { name: "Your account is not a platform administrator" }),
    ).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Sign out" })).toBeInTheDocument();
    expect(screen.queryByText(/could not reach/i)).not.toBeInTheDocument();
    // Nothing but /me was requested.
    expect(backend.calls.map((call) => call.path)).toEqual(["/me"]);
  });

  it("signs out from the 403 screen and returns to sign-in", async () => {
    const backend = createFakeBackend({ scopes: ["openid"] });
    renderApp({ backend });
    await userEvent.click(await screen.findByRole("button", { name: "Sign out" }));
    expect(
      await screen.findByRole("heading", { name: "You have been signed out" }),
    ).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Sign in again" })).toBeInTheDocument();
    expect(window.sessionStorage.getItem("ledgermind.admin.access_token")).toBeNull();
    // This account cannot use the admin revoke endpoint, so only the provider is asked.
    expect(backend.calls.map((call) => call.path)).toEqual(["/me"]);
  });

  it("returns to sign-in with an expiry message when the API answers 401", async () => {
    const backend = createFakeBackend();
    const original = backend.handle;
    backend.handle = (method, target, body, bearer) =>
      target.includes("/tenants")
        ? { status: 401, body: { error: { code: "UNAUTHENTICATED", message: "expired" } } }
        : original(method, target, body, bearer);
    renderApp({ backend, path: "/tenants" });
    expect(
      await screen.findByRole("heading", { name: "Your session expired" }),
    ).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Sign in again" })).toBeInTheDocument();
    expect(window.sessionStorage.getItem("ledgermind.admin.access_token")).toBeNull();
  });

  it("shows the subject and navigation once signed in as an admin", async () => {
    const backend = createFakeBackend();
    renderApp({ backend });
    expect(await screen.findByRole("heading", { name: "Overview" })).toBeInTheDocument();
    expect(await screen.findByText(backend.subject)).toBeInTheDocument();
    const nav = screen.getByRole("navigation", { name: "Admin sections" });
    for (const label of [
      "Tenants",
      "Users",
      "Plans and prices",
      "Subscriptions",
      "AI providers",
      "Audit log",
    ]) {
      expect(within(nav).getByRole("link", { name: label })).toBeInTheDocument();
    }
    await waitFor(() => expect(screen.getByText("Monthly recurring revenue")).toBeInTheDocument());
  });

  it("signs out from the shell: revokes at the API and the provider, then says so", async () => {
    const backend = createFakeBackend();
    const { fetchSpy } = renderApp({ backend });
    await screen.findByText(backend.subject);
    await userEvent.click(screen.getByRole("button", { name: "Sign out" }));

    expect(
      await screen.findByRole("heading", { name: "You have been signed out" }),
    ).toBeInTheDocument();
    expect(backend.revokedTokens.has("test-token")).toBe(true);
    const urls = fetchSpy.mock.calls.map((call) => String(call[0]));
    expect(urls.some((url) => url.endsWith("/oauth/revoke"))).toBe(true);
    expect(getAccessToken()).toBeNull();
    expect(window.sessionStorage.length).toBe(0);
    // No authenticated data is left on screen.
    expect(screen.queryByText(backend.subject)).not.toBeInTheDocument();
    expect(screen.queryByRole("navigation", { name: "Admin sections" })).not.toBeInTheDocument();
  });

  it("sends the browser to end_session when an ID token was received at sign-in", async () => {
    const backend = createFakeBackend();
    const { navigations } = renderApp({ backend });
    window.sessionStorage.setItem("ledgermind.admin.id_token", "the-id-token");
    await screen.findByText(backend.subject);
    await userEvent.click(screen.getByRole("button", { name: "Sign out" }));
    await waitFor(() => expect(navigations).toHaveLength(1));
    const target = new URL(navigations[0] ?? "");
    expect(target.pathname).toBe("/oauth/end_session");
    expect(target.searchParams.get("id_token_hint")).toBe("the-id-token");
    expect(target.searchParams.get("state")).toBe("signed-out");
    expect(target.searchParams.get("post_logout_redirect_uri")).toBe(
      `${window.location.origin}/auth/callback`,
    );
  });

  it("toasts when the server could not confirm the revocation, but still signs out", async () => {
    const backend = createFakeBackend();
    const { fetchSpy } = renderApp({ backend });
    await screen.findByText(backend.subject);
    fetchSpy.mockImplementation(async () => {
      throw new TypeError("Failed to fetch");
    });
    await userEvent.click(screen.getByRole("button", { name: "Sign out" }));
    expect(
      await screen.findByRole("heading", { name: "You have been signed out" }),
    ).toBeInTheDocument();
    expect((await screen.findAllByText(UNCONFIRMED_MESSAGE)).length).toBeGreaterThan(0);
    expect(getAccessToken()).toBeNull();
  });

  it("shows the signed-out screen when the end-session redirect returns", async () => {
    renderApp({ token: null, path: "/auth/callback?state=signed-out" });
    expect(
      await screen.findByRole("heading", { name: "You have been signed out" }),
    ).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Sign in again" })).toBeInTheDocument();
  });

  it("does not let a stray signed-out link end a live session", async () => {
    const backend = createFakeBackend();
    renderApp({ backend, path: "/auth/callback?state=signed-out" });
    expect(await screen.findByRole("heading", { name: "Overview" })).toBeInTheDocument();
    expect(getAccessToken()).toBe("test-token");
  });

  it("shows a calm progress state while the callback exchanges the code", async () => {
    renderApp({
      token: null,
      path: "/auth/callback?code=c&state=s1",
      before: () => {
        window.sessionStorage.setItem("ledgermind.admin.oauth_state", "s1");
        window.sessionStorage.setItem("ledgermind.admin.pkce_verifier", "v1");
        window.sessionStorage.setItem("ledgermind.admin.oauth_started", String(Date.now()));
        vi.stubGlobal("fetch", () => new Promise(() => undefined));
      },
    });
    expect(await screen.findByRole("heading", { name: "Signing you in" })).toBeInTheDocument();
    expect(screen.getAllByRole("status").length).toBeGreaterThan(0);
  });
});
