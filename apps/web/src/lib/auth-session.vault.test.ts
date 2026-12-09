import "fake-indexeddb/auto";

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import earlierRecord from "./__fixtures__/earlier-session-record.json?raw";

// These tests use the real vault and a real (fake-indexeddb) key store: what the
// browser keeps about a sign-in is sealed, and a reload or another tab opens it.

const RECORD = "ledgermind.oauth_session.v1";
const FENCE = "ledgermind.oauth_session_epoch";
const ACCESS = "ledgermind.access_token";
const VERIFIER = "ledgermind.pkce_verifier";
const ACCESS_TOKEN = "synthetic-access-token-1";
const REFRESH_TOKEN = "synthetic-refresh-token-1";

type SessionModule = typeof import("./auth-session");

function resetKeyStore(): Promise<void> {
  return new Promise((resolve) => {
    const request = indexedDB.deleteDatabase("ledgermind.vault");
    request.onsuccess = () => resolve();
    request.onerror = () => resolve();
    request.onblocked = () => resolve();
  });
}

/** A fresh page: modules start again, storage and the key store stay. */
async function reload(): Promise<SessionModule> {
  vi.resetModules();
  return import("./auth-session");
}

async function signIn(auth: SessionModule): Promise<string> {
  await auth.acceptWebSession(
    { access_token: ACCESS_TOKEN, refresh_token: REFRESH_TOKEN, expires_in: 900 },
    auth.sessionEpoch(),
  );
  return auth.authSessionId()!;
}

beforeEach(async () => {
  vi.unstubAllGlobals();
  localStorage.clear();
  sessionStorage.clear();
  await resetKeyStore();
  window.__LEDGERMIND_CONFIG__ = {
    authIssuerUrl: "https://synthetic-issuer.example",
    authClientId: "synthetic-web-client",
    authAudience: "synthetic-ledger-api",
    local: false,
    desktop: false,
  };
});

afterEach(() => {
  vi.unstubAllGlobals();
  delete window.__LEDGERMIND_CONFIG__;
});

describe("the saved web sign-in", () => {
  it("is kept sealed, with no token readable in storage", async () => {
    const auth = await reload();
    await signIn(auth);
    const stored = localStorage.getItem(RECORD)!;
    expect(stored.startsWith("lm1.")).toBe(true);
    for (let index = 0; index < localStorage.length; index += 1) {
      const value = localStorage.getItem(localStorage.key(index)!)!;
      expect(value).not.toContain(ACCESS_TOKEN);
      expect(value).not.toContain(REFRESH_TOKEN);
    }
    expect(localStorage.getItem(ACCESS)).toBeNull();
    expect(auth.readSessionAccessToken()).toBe(ACCESS_TOKEN);
  });

  it("is opened again after a reload", async () => {
    const first = await reload();
    const id = await signIn(first);
    const second = await reload();
    expect(second.readSessionAccessToken()).toBeNull();
    await second.hydrateSession();
    expect(second.authSessionId()).toBe(id);
    expect(second.readSessionAccessToken()).toBe(ACCESS_TOKEN);
    await expect(second.getValidAccessToken()).resolves.toBe(ACCESS_TOKEN);
  });

  it("is seen by another tab that opens it with the same key", async () => {
    const tabA = await reload();
    const id = await signIn(tabA);
    const tabB = await reload();
    await expect(tabB.getValidAccessToken()).resolves.toBe(ACCESS_TOKEN);
    expect(tabB.authSessionId()).toBe(id);
  });

  it("seals a record, and drops a token copy, that an earlier version kept in the clear", async () => {
    // The record as the version before this one saved it (a fixture, not written here).
    localStorage.setItem(RECORD, earlierRecord);
    localStorage.setItem(FENCE, "synthetic-earlier-session-id");
    localStorage.setItem(ACCESS, "synthetic-earlier-copy");
    expect(localStorage.getItem(RECORD)).toContain("synthetic-earlier-access-token");

    const upgraded = await reload();
    await upgraded.hydrateSession();
    expect(localStorage.getItem(RECORD)!.startsWith("lm1.")).toBe(true);
    expect(localStorage.getItem(RECORD)).not.toContain("synthetic-earlier");
    expect(localStorage.getItem(ACCESS)).toBeNull();
    expect(upgraded.readSessionAccessToken()).toBe("synthetic-earlier-access-token");
  });

  it("is dropped when the key is gone, so signing in again works", async () => {
    const first = await reload();
    await signIn(first);
    await resetKeyStore();

    const next = await reload();
    await next.hydrateSession();
    expect(localStorage.getItem(RECORD)).toBeNull();
    expect(next.readSessionAccessToken()).toBeNull();
    expect(next.sessionNotice()).toMatch(/sign in again/i);

    const epoch = next.sessionEpoch();
    await next.acceptWebSession(
      { access_token: "synthetic-access-token-2", refresh_token: "synthetic-refresh-token-2" },
      epoch,
    );
    expect(next.readSessionAccessToken()).toBe("synthetic-access-token-2");
  });

  it("is refused, not opened, when another place's sealed text is put in its slot", async () => {
    const first = await reload();
    await signIn(first);
    const vault = await import("./session-vault");
    localStorage.setItem(RECORD, await vault.protect('{"version":1,"pending":[]}', VERIFIER));
    const next = await reload();
    await next.hydrateSession();
    expect(localStorage.getItem(RECORD)).toBeNull();
    expect(next.readSessionAccessToken()).toBeNull();
    expect(localStorage.getItem(FENCE)).not.toBeNull();
  });
});

describe("the sign-in verifier", () => {
  it("is kept sealed while the person is away at the sign-in page", async () => {
    const assign = vi.fn();
    vi.stubGlobal("window", {
      __LEDGERMIND_CONFIG__: window.__LEDGERMIND_CONFIG__,
      location: { origin: "http://localhost:3000", assign },
    });
    vi.resetModules();
    const auth = await import("./auth");
    await auth.beginSignIn();

    const url = new URL(assign.mock.calls[0]?.[0] as string);
    const stored = sessionStorage.getItem(VERIFIER)!;
    expect(stored.startsWith("lm1.")).toBe(true);

    const vault = await import("./session-vault");
    const verifier = await vault.unprotect(stored, VERIFIER);
    expect(verifier.length).toBeGreaterThanOrEqual(43);
    expect(stored).not.toContain(verifier);
    const digest = new Uint8Array(
      await crypto.subtle.digest("SHA-256", new TextEncoder().encode(verifier)),
    );
    const expected = btoa(String.fromCharCode(...digest))
      .replaceAll("+", "-")
      .replaceAll("/", "_")
      .replace(/=+$/, "");
    expect(url.searchParams.get("code_challenge")).toBe(expected);

    // The sign-out generation it was started under is kept sealed too.
    const epoch = sessionStorage.getItem("ledgermind.oauth_started_epoch")!;
    expect(epoch.startsWith("lm1.")).toBe(true);
    expect(await vault.unprotect(epoch, "ledgermind.oauth_started_epoch")).toBe(
      localStorage.getItem(FENCE) ?? "",
    );
  });
});
