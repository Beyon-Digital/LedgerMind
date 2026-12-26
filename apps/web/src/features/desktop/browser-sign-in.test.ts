import { beforeEach, describe, expect, it, vi } from "vitest";
import { protectedForTest } from "../../lib/session-vault.fake";

vi.mock("../../lib/session-vault", () => import("../../lib/session-vault.fake"));

const LINK = "ledgermind://auth/callback";
const config = {
  authIssuerUrl: "https://identity.example",
  authClientId: "ledger-desktop",
  authAudience: "ledger-api",
};

beforeEach(() => {
  vi.resetModules();
  vi.unstubAllGlobals();
  localStorage.clear();
  sessionStorage.clear();
});

/** The address a sign-in goes to from a page with this set-up. */
async function asked(
  page: Partial<Window>,
  start: "beginSignIn" | "beginCloudConnect" = "beginSignIn",
): Promise<URL> {
  const assign = vi.fn();
  vi.stubGlobal("window", {
    ...page,
    location: { origin: "http://127.0.0.1:51234", assign },
  });
  const auth = await import("../../lib/auth");
  await auth[start]();
  return new URL(assign.mock.calls[0]?.[0] as string);
}

describe("signing in from the desktop app", () => {
  it("comes back through the app's link, with PKCE and a state", async () => {
    const url = await asked(
      {
        __LEDGERMIND_CONFIG__: { ...config, local: true, desktop: true },
        __LEDGERMIND_DESKTOP__: { places: [], signIn: LINK },
      },
      "beginCloudConnect",
    );
    expect(url.searchParams.get("redirect_uri")).toBe(LINK);
    // What the shell insists on before it opens the browser (signin.rs).
    expect(url.pathname.endsWith("/oauth/authorize")).toBe(true);
    expect(url.searchParams.get("response_type")).toBe("code");
    expect(url.searchParams.get("code_challenge_method")).toBe("S256");
    expect(url.searchParams.get("code_challenge")).toMatch(/^[\w-]{43}$/);
    expect(url.searchParams.get("state")).toMatch(/^[\w.~-]{16,200}$/);
    expect(sessionStorage.getItem("ledgermind.oauth_state")).toBe(url.searchParams.get("state"));
  });

  it("stays in the window for a server that has not registered the link", async () => {
    const page = { __LEDGERMIND_DESKTOP__: { places: [], signIn: LINK } };
    const before = await asked({ __LEDGERMIND_CONFIG__: config, ...page });
    expect(before.searchParams.get("redirect_uri")).toBe("http://127.0.0.1:51234/auth/callback");
    vi.resetModules();
    const after = await asked({
      __LEDGERMIND_CONFIG__: { ...config, desktopSignIn: true },
      ...page,
    });
    expect(after.searchParams.get("redirect_uri")).toBe(LINK);
  });

  it("never uses the link in an ordinary browser", async () => {
    const url = await asked({ __LEDGERMIND_CONFIG__: { ...config, desktopSignIn: true } });
    expect(url.searchParams.get("redirect_uri")).toBe("http://127.0.0.1:51234/auth/callback");
  });

  it("names the same link when the runtime exchanges the code", async () => {
    window.__LEDGERMIND_CONFIG__ = { ...config, local: true, desktop: true };
    window.__LEDGERMIND_DESKTOP__ = { places: [], signIn: LINK };
    window.history.replaceState({}, "", "/auth/callback?code=one-use&state=expected-state-1");
    const key = "ledgermind.pkce_verifier";
    sessionStorage.setItem(key, protectedForTest("the-verifier", key));
    sessionStorage.setItem("ledgermind.oauth_state", "expected-state-1");
    sessionStorage.setItem("ledgermind.oauth_started", String(Date.now()));
    sessionStorage.setItem("ledgermind.auth_intent", "cloud");
    const fetcher = vi.fn().mockResolvedValue(Response.json({ connected: true }));
    vi.stubGlobal("fetch", fetcher);
    const auth = await import("../../lib/auth");
    await expect(auth.finishAuthCallback()).resolves.toBe("/app/settings");
    const [url, request] = fetcher.mock.calls[0] as [string, RequestInit];
    expect(url).toBe("/api/v1/local/cloud/sign-in");
    expect(JSON.parse(request.body as string)).toEqual({
      code: "one-use",
      code_verifier: "the-verifier",
      redirect_uri: LINK,
    });
    delete window.__LEDGERMIND_DESKTOP__;
  });
});
