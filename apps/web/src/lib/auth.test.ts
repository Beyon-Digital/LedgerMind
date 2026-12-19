import { beforeEach, describe, expect, it, vi } from "vitest";

import { protectedForTest } from "./session-vault.fake";

// Encryption has its own tests; the callback tests only need a verifier that opens.
vi.mock("./session-vault", () => import("./session-vault.fake"));

beforeEach(() => {
  vi.resetModules();
  vi.unstubAllGlobals();
  localStorage.clear();
  sessionStorage.clear();
  window.__LEDGERMIND_CONFIG__ = {
    authIssuerUrl: "https://identity.example",
    authClientId: "ledger-web",
    authAudience: "ledger-api",
  };
});

function callback(query = "code=one-use-code&state=expected"): void {
  window.history.replaceState({}, "", `/auth/callback?${query}`);
  sessionStorage.setItem(
    "ledgermind.pkce_verifier",
    protectedForTest("pkce-secret", "ledgermind.pkce_verifier"),
  );
  sessionStorage.setItem("ledgermind.oauth_state", "expected");
  sessionStorage.setItem("ledgermind.oauth_started", String(Date.now()));
}

function webAccessToken(overrides: Record<string, unknown> = {}): string {
  const encode = (value: object) =>
    btoa(JSON.stringify(value)).replaceAll("+", "-").replaceAll("/", "_").replace(/=+$/, "");
  const now = Math.floor(Date.now() / 1000);
  // Contract-shaped parsing fixture; real RS256 verification belongs to the API tests.
  return `${encode({ alg: "RS256", typ: "JWT", kid: "synthetic" })}.${encode({
    iss: "https://identity.example",
    aud: "ledger-api",
    type: "access",
    sub: "10000000-0000-4000-8000-000000000001",
    iat: now,
    exp: now + 900,
    ...overrides,
  })}.${btoa("synthetic-signature").replace(/=+$/, "")}`;
}

describe("secure sign-in completion", () => {
  it("bounds an incomplete code-exchange body without replaying the one-use code", async () => {
    vi.useFakeTimers();
    try {
      callback();
      const fetcher = vi.fn(async (_url: string, init: RequestInit) => ({
        ok: true,
        json: () =>
          new Promise((_resolve, reject) => {
            init.signal!.addEventListener(
              "abort",
              () => reject(new DOMException("Aborted", "AbortError")),
              { once: true },
            );
          }),
      }));
      vi.stubGlobal("fetch", fetcher);
      const auth = await import("./auth");
      const exchange = auth.finishAuthCallback();
      const outcome = expect(exchange).rejects.toThrow("did not respond in time");
      await vi.advanceTimersByTimeAsync(10_001);
      await outcome;
      expect(fetcher).toHaveBeenCalledTimes(1);
      expect(sessionStorage.getItem("ledgermind.pkce_verifier")).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });
  it("shares a single-use exchange and consumes the validated return location", async () => {
    callback();
    const token = webAccessToken();
    const fetcher = vi
      .fn()
      .mockResolvedValue(
        Response.json({ access_token: token, token_type: "Bearer", expires_in: 900 }),
      );
    vi.stubGlobal("fetch", fetcher);
    const auth = await import("./auth");
    auth.rememberAuthReturnPath("/app/documents?status=review#latest");
    const first = auth.finishAuthCallback();
    expect(auth.finishAuthCallback()).toBe(first);
    await expect(first).resolves.toBe("/app/documents?status=review#latest");
    expect(fetcher).toHaveBeenCalledTimes(1);
    expect(auth.readAccessToken()).toBe(token);
    expect(sessionStorage.getItem("ledgermind.after_sign_in")).toBeNull();
    expect(sessionStorage.getItem("ledgermind.pkce_verifier")).toBeNull();
  });

  it("rejects a callback token from the wrong issuer before saving a web session", async () => {
    callback();
    const token = webAccessToken({ iss: "https://synthetic-other-issuer.example" });
    const fetcher = vi
      .fn()
      .mockResolvedValue(
        Response.json({ access_token: token, token_type: "Bearer", expires_in: 900 }),
      );
    vi.stubGlobal("fetch", fetcher);
    const auth = await import("./auth");
    await expect(auth.finishAuthCallback()).rejects.toThrow(/does not match/i);
    expect(fetcher).toHaveBeenCalledOnce();
    expect(auth.readAccessToken()).toBeNull();
    expect(localStorage.getItem("ledgermind.access_token")).toBeNull();
    expect(localStorage.getItem("ledgermind.oauth_session.v1")).toBeNull();
    expect(sessionStorage.getItem("ledgermind.pkce_verifier")).toBeNull();
  });

  it.each([
    "https://outside.example/app/home",
    "//outside.example/app/home",
    "/app/../auth/callback",
    "/app/%2e%2e/auth/callback",
    "/app/%5coutside.example",
    "/app/sign-in",
    "/app/verify-code?email=person",
    "/app/home\n",
    "/app/%broken",
  ])("rejects unsafe or looping stored return paths: %s", async (path) => {
    const auth = await import("./auth");
    expect(auth.safeAuthReturnPath(path)).toBeNull();
    sessionStorage.setItem("ledgermind.after_sign_in", path);
    expect(auth.consumeAuthReturnPath()).toBe("/app/choose-workspace");
    expect(sessionStorage.getItem("ledgermind.after_sign_in")).toBeNull();
  });

  it.each(["/app/onboarding", "/app/onboarding?from=marketing"])(
    "sends a sign-in that was headed for %s through the workspace choice",
    async (path) => {
      const auth = await import("./auth");
      auth.rememberAuthReturnPath(path);
      expect(auth.consumeAuthReturnPath()).toBe("/app/choose-workspace");
    },
  );

  it("connects cloud AI without replacing the local session bearer", async () => {
    callback();
    localStorage.setItem("ledgermind.access_token", "local-session");
    sessionStorage.setItem("ledgermind.auth_intent", "cloud");
    const fetcher = vi
      .fn()
      .mockResolvedValueOnce(Response.json({ access_token: "cloud-token" }))
      .mockResolvedValueOnce(Response.json({ connected: true }));
    vi.stubGlobal("fetch", fetcher);
    const auth = await import("./auth");
    await expect(auth.finishAuthCallback()).resolves.toBe("/app/settings");
    expect(auth.readAccessToken()).toBe("local-session");
    expect(fetcher).toHaveBeenNthCalledWith(
      2,
      "/api/v1/local/cloud/connect",
      expect.objectContaining({
        headers: expect.objectContaining({ authorization: "Bearer local-session" }),
        body: JSON.stringify({ token: "cloud-token" }),
      }),
    );
  });

  it("hands the refresh token and lifetime to the local runtime so it can renew the sign-in", async () => {
    callback();
    localStorage.setItem("ledgermind.access_token", "local-session");
    sessionStorage.setItem("ledgermind.auth_intent", "cloud");
    const fetcher = vi
      .fn()
      .mockResolvedValueOnce(
        Response.json({ access_token: "cloud-token", refresh_token: "r1", expires_in: 900 }),
      )
      .mockResolvedValueOnce(Response.json({ connected: true }));
    vi.stubGlobal("fetch", fetcher);
    const auth = await import("./auth");
    await auth.finishAuthCallback();
    expect(fetcher).toHaveBeenNthCalledWith(
      2,
      "/api/v1/local/cloud/connect",
      expect.objectContaining({
        body: JSON.stringify({ token: "cloud-token", refresh_token: "r1", expires_in: 900 }),
      }),
    );
  });

  it("explains provider cancellation and clears authorization secrets", async () => {
    callback("error=access_denied&state=expected");
    const fetcher = vi.fn();
    vi.stubGlobal("fetch", fetcher);
    const auth = await import("./auth");
    await expect(auth.finishAuthCallback()).rejects.toThrow("Sign-in was cancelled");
    expect(fetcher).not.toHaveBeenCalled();
    expect(sessionStorage.getItem("ledgermind.pkce_verifier")).toBeNull();
  });

  it("rejects mismatched state and expired flows before exchanging", async () => {
    callback();
    sessionStorage.setItem("ledgermind.oauth_started", String(Date.now() - 11 * 60 * 1000));
    const fetcher = vi.fn();
    vi.stubGlobal("fetch", fetcher);
    const auth = await import("./auth");
    await expect(auth.finishAuthCallback()).rejects.toThrow("expired");
    callback("code=other-code&state=untrusted");
    await expect(auth.finishAuthCallback()).rejects.toThrow("incomplete or expired");
    expect(fetcher).not.toHaveBeenCalled();
  });

  it("clears failed flows and accepts a subsequent fresh callback", async () => {
    callback();
    const token = webAccessToken();
    const fetcher = vi
      .fn()
      .mockResolvedValueOnce(Response.json({ error: "invalid_grant" }, { status: 400 }))
      .mockResolvedValueOnce(
        Response.json({ access_token: token, token_type: "Bearer", expires_in: 900 }),
      );
    vi.stubGlobal("fetch", fetcher);
    const auth = await import("./auth");
    await expect(auth.finishAuthCallback()).rejects.toThrow("expired or was already used");
    callback("code=fresh-code&state=expected");
    await expect(auth.finishAuthCallback()).resolves.toBe("/app/choose-workspace");
    expect(auth.readAccessToken()).toBe(token);
  });
});

describe("deployed sign-in methods", () => {
  it("requests the workspace scopes required by preferences in the authorize URL", async () => {
    const assign = vi.fn();
    vi.stubGlobal("window", {
      __LEDGERMIND_CONFIG__: window.__LEDGERMIND_CONFIG__,
      location: { origin: "http://localhost:3000", assign },
    });
    vi.stubGlobal("crypto", {
      getRandomValues: (bytes: Uint8Array) => bytes.fill(1),
      randomUUID: () => "synthetic-oauth-state",
      subtle: { digest: async () => new Uint8Array(32).buffer },
    });
    const auth = await import("./auth");
    await auth.beginSignIn();
    const url = new URL(assign.mock.calls[0]?.[0] as string);
    expect(url.origin).toBe("https://identity.example");
    expect(url.pathname).toBe("/oauth/authorize");
    expect(url.searchParams.get("scope")?.split(" ")).toEqual(
      expect.arrayContaining([
        "workspace:read",
        "workspace:write",
        "invoice:approve",
        "ledger:read",
        "copilot:write",
      ]),
    );
    vi.unstubAllGlobals();
  });

  it("never probes the development token issuer in a production client", async () => {
    vi.stubEnv("DEV", false);
    const fetcher = vi.fn();
    vi.stubGlobal("fetch", fetcher);
    const emailAuth = await import("./email-auth");
    await expect(emailAuth.devAuthAvailable()).resolves.toBe(false);
    await expect(emailAuth.requestEmailCode("owner@example.com")).resolves.toMatchObject({
      delivered: false,
    });
    expect(fetcher).not.toHaveBeenCalled();
    vi.unstubAllEnvs();
  });
});
