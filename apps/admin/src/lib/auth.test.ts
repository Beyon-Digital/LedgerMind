import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  AuthError,
  buildAuthorizationUrl,
  completeSignIn,
  getAccessToken,
  clearLocalSession,
  readCallback,
} from "./auth";

async function startedState(): Promise<{ state: string; url: URL }> {
  const url = new URL(await buildAuthorizationUrl());
  return { state: url.searchParams.get("state") ?? "", url };
}

describe("PKCE sign-in", () => {
  beforeEach(() => clearLocalSession());
  afterEach(() => vi.unstubAllGlobals());

  it("builds an S256 authorization request with audience, scope and redirect", async () => {
    const { url, state } = await startedState();
    expect(url.origin + url.pathname).toBe("http://127.0.0.1:8001/oauth/authorize");
    const p = url.searchParams;
    expect(p.get("response_type")).toBe("code");
    expect(p.get("client_id")).toBe("ledgermind-admin-local");
    expect(p.get("code_challenge_method")).toBe("S256");
    expect(p.get("code_challenge")).toMatch(/^[A-Za-z0-9_-]{43}$/);
    expect(p.get("resource")).toBe("http://127.0.0.1:8001/control-plane/v1");
    expect(p.get("scope")).toBe("openid profile email platform:admin");
    expect(p.get("redirect_uri")).toBe(`${window.location.origin}/auth/callback`);
    expect(state).toHaveLength(36);
    // The verifier stays in sessionStorage and is never put in the URL.
    const verifier = window.sessionStorage.getItem("ledgermind.admin.pkce_verifier");
    expect(verifier).toBeTruthy();
    expect(url.toString()).not.toContain(verifier as string);
  });

  it("rejects a callback whose state does not match and clears the stored values", async () => {
    await startedState();
    expect(() => readCallback("?code=abc&state=not-the-state")).toThrow(AuthError);
    expect(window.sessionStorage.getItem("ledgermind.admin.pkce_verifier")).toBeNull();
    expect(window.sessionStorage.getItem("ledgermind.admin.oauth_state")).toBeNull();
  });

  it("rejects a callback with no pending sign-in", () => {
    expect(() => readCallback("?code=abc&state=anything")).toThrow(AuthError);
  });

  it("rejects an expired sign-in and a provider error", async () => {
    const { state } = await startedState();
    window.sessionStorage.setItem(
      "ledgermind.admin.oauth_started",
      String(Date.now() - 11 * 60 * 1000),
    );
    expect(() => readCallback(`?code=abc&state=${state}`)).toThrow(/expired/);
    const second = await startedState();
    expect(() => readCallback(`?error=access_denied&state=${second.state}`)).toThrow(/cancelled/);
  });

  it("exchanges the code with the verifier and keeps the token out of localStorage", async () => {
    const { state } = await startedState();
    const verifier = window.sessionStorage.getItem("ledgermind.admin.pkce_verifier");
    const fetchMock = vi.fn(
      async () => new Response(JSON.stringify({ access_token: "tok-123" }), { status: 200 }),
    );
    vi.stubGlobal("fetch", fetchMock);

    await completeSignIn(`?code=the-code&state=${state}`);

    const [url, init] = fetchMock.mock.calls[0] as unknown as [string, RequestInit];
    expect(url).toBe("http://127.0.0.1:8001/oauth/token");
    const body = new URLSearchParams(String(init.body));
    expect(body.get("grant_type")).toBe("authorization_code");
    expect(body.get("code")).toBe("the-code");
    expect(body.get("code_verifier")).toBe(verifier);
    expect(body.get("resource")).toBe("http://127.0.0.1:8001/control-plane/v1");

    expect(getAccessToken()).toBe("tok-123");
    expect(window.sessionStorage.getItem("ledgermind.admin.access_token")).toBe("tok-123");
    expect(window.localStorage.getItem("ledgermind.admin.access_token")).toBeNull();
    // Verifier and state are single use.
    expect(window.sessionStorage.getItem("ledgermind.admin.pkce_verifier")).toBeNull();

    clearLocalSession();
    expect(getAccessToken()).toBeNull();
    expect(window.sessionStorage.getItem("ledgermind.admin.access_token")).toBeNull();
  });

  it("does not call the token endpoint when state validation fails", async () => {
    await startedState();
    const fetchMock = vi.fn();
    vi.stubGlobal("fetch", fetchMock);
    await expect(completeSignIn("?code=abc&state=forged")).rejects.toBeInstanceOf(AuthError);
    expect(fetchMock).not.toHaveBeenCalled();
  });
});
