const mockExchange = jest.fn();
const mockPersist = jest.fn().mockResolvedValue(undefined);
const mockDelete = jest.fn().mockResolvedValue(undefined);
const mockRead = jest.fn().mockResolvedValue(null);
/** The token endpoint. */
const mockRefresh = jest.fn();
const mockRevoke = jest.fn().mockResolvedValue(true);

jest.mock("expo-secure-store", () => ({
  getItemAsync: (...args: unknown[]) => mockRead(...args),
  setItemAsync: (...args: unknown[]) => mockPersist(...args),
  deleteItemAsync: (...args: unknown[]) => mockDelete(...args),
}));
jest.mock("expo-auth-session", () => ({
  makeRedirectUri: () => "ledgermind://",
  ResponseType: { Code: "code" },
  exchangeCodeAsync: (...args: unknown[]) => mockExchange(...args),
  revokeAsync: (...args: unknown[]) => mockRevoke(...args),
}));
jest.mock("expo-web-browser", () => ({ maybeCompleteAuthSession: jest.fn() }));
jest.mock("../src/lib/config", () => ({
  authConfigured: () => true,
  setLocalServerUrl: jest.fn(),
  runtimeConfig: () => ({
    authIssuerUrl: "https://identity.example",
    authClientId: "ledger-mobile",
    authAudience: "ledger-api",
  }),
}));

import appJson from "../app.json";
import {
  acceptToken,
  authRequestConfig,
  exchangeCode,
  freshAccessToken,
  onAuthChange,
  readAccessToken,
  redirectUri,
  renewSession,
  restoreSession,
  resumeSession,
  signOut,
} from "../src/lib/auth";

const realFetch = globalThis.fetch;
const answer = (status: number, body: unknown) => ({
  ok: status < 400,
  status,
  json: async () => {
    if (typeof body === "string") throw new SyntaxError("not JSON");
    return body;
  },
});
const renewed = (n: number, expires_in = 900) =>
  answer(200, {
    access_token: `session-${n}`,
    refresh_token: `renew-${n}`,
    expires_in,
  });
const noConnection = () => new TypeError("Network request failed");
/** The refresh token each request to the token endpoint carried. */
const sentRenewals = () =>
  mockRefresh.mock.calls.map(([, init]) =>
    new URLSearchParams(String((init as RequestInit).body)).get(
      "refresh_token",
    ),
  );

beforeEach(async () => {
  await signOut();
  jest.clearAllMocks();
  mockPersist.mockResolvedValue(undefined);
  mockRead.mockResolvedValue(null);
  mockRefresh.mockReset();
  globalThis.fetch = mockRefresh as unknown as typeof fetch;
});
afterEach(() => {
  jest.useRealTimers();
  globalThis.fetch = realFetch;
});

describe("native authentication", () => {
  it("returns to an address the auth service accepts for a native client", () => {
    // Reverse-domain scheme and one slash; app.json's own id, so iOS and Android
    // open this app.
    expect(redirectUri()).toBe(`${appJson.expo.ios.bundleIdentifier}:/`);
    expect(appJson.expo.android.package).toBe(
      appJson.expo.ios.bundleIdentifier,
    );
    expect(authRequestConfig()?.config.redirectUri).toBe(redirectUri());
  });

  it("shares one PKCE exchange and forwards the configured resource", async () => {
    mockExchange.mockResolvedValue({ accessToken: "session" });
    const request = { codeVerifier: "verifier" };
    const first = exchangeCode(request, "single-use-code");
    expect(exchangeCode(request, "single-use-code")).toBe(first);
    await first;
    expect(mockExchange).toHaveBeenCalledTimes(1);
    expect(mockExchange).toHaveBeenCalledWith(
      expect.objectContaining({
        extraParams: { code_verifier: "verifier", resource: "ledger-api" },
      }),
      expect.anything(),
    );
    expect(readAccessToken()).toBe("session");
    expect(mockPersist).toHaveBeenCalledWith(
      "ledgermind.access_token",
      "session",
    );
  });

  it("requires PKCE before contacting the provider", async () => {
    await expect(
      exchangeCode({ codeVerifier: undefined }, "code"),
    ).rejects.toThrow("incomplete or expired");
    expect(mockExchange).not.toHaveBeenCalled();
  });

  it("does not publish a session when SecureStore fails", async () => {
    await acceptToken("previous-session");
    const listener = jest.fn();
    const unsubscribe = onAuthChange(listener);
    mockPersist.mockRejectedValueOnce(new Error("SecureStore unavailable"));
    await expect(acceptToken("unpersisted-session")).rejects.toThrow(
      "SecureStore unavailable",
    );
    expect(readAccessToken()).toBe("previous-session");
    expect(listener).not.toHaveBeenCalled();
    unsubscribe();
  });

  const signIn = async (expiresIn: number) => {
    mockExchange.mockResolvedValue({
      accessToken: "session",
      refreshToken: "renew-1",
      expiresIn,
    });
    await exchangeCode({ codeVerifier: "verifier" }, `code-${expiresIn}`);
  };

  it("renews a session that is about to run out, once for everyone", async () => {
    await signIn(30);
    mockRefresh.mockResolvedValue(renewed(2));
    await expect(
      Promise.all([freshAccessToken(), freshAccessToken()]),
    ).resolves.toEqual(["session-2", "session-2"]);
    expect(mockRefresh).toHaveBeenCalledTimes(1);
    expect(mockRefresh.mock.calls[0][0]).toBe(
      "https://identity.example/oauth/token",
    );
    const body = new URLSearchParams(mockRefresh.mock.calls[0][1].body);
    expect(Object.fromEntries(body)).toEqual({
      grant_type: "refresh_token",
      client_id: "ledger-mobile",
      refresh_token: "renew-1",
      resource: "ledger-api",
    });
    expect(mockPersist).toHaveBeenCalledWith(
      "ledgermind.renewal",
      expect.stringContaining("renew-2"),
    );
  });

  it("leaves a session with time left alone", async () => {
    await signIn(900);
    await expect(freshAccessToken()).resolves.toBe("session");
    expect(mockRefresh).not.toHaveBeenCalled();
  });

  describe("with no connection", () => {
    /** Signed in, and the access token has since run out. */
    const expire = async () => {
      jest.useFakeTimers({ doNotFake: ["nextTick", "queueMicrotask"] });
      await signIn(900);
      jest.setSystemTime(Date.now() + 901_000);
    };

    it("stays signed in, and renews once the connection is back", async () => {
      await expire();
      const listener = jest.fn();
      const stop = onAuthChange(listener);
      mockRefresh.mockRejectedValueOnce(noConnection());
      // The old token has run out: nothing may be sent with it.
      await expect(freshAccessToken()).rejects.toThrow(
        "Can’t reach the server.",
      );
      expect(readAccessToken()).toBe("session");
      expect(listener).not.toHaveBeenCalled();
      expect(mockDelete).not.toHaveBeenCalledWith("ledgermind.renewal");

      mockRefresh.mockResolvedValueOnce(renewed(2));
      await expect(freshAccessToken()).resolves.toBe("session-2");
      expect(sentRenewals()).toEqual(["renew-1", "renew-1"]);
      stop();
    });

    it("goes on using a token that has not run out yet", async () => {
      await signIn(30);
      mockRefresh.mockRejectedValue(noConnection());
      await expect(freshAccessToken()).resolves.toBe("session");
    });

    it("tries again by itself, and when the app comes to the front", async () => {
      await expire();
      mockRefresh.mockRejectedValueOnce(noConnection());
      await expect(freshAccessToken()).rejects.toThrow();
      mockRefresh.mockRejectedValueOnce(noConnection());
      await jest.advanceTimersByTimeAsync(5_000);
      expect(mockRefresh).toHaveBeenCalledTimes(2);

      mockRefresh.mockResolvedValueOnce(renewed(2));
      await resumeSession();
      expect(readAccessToken()).toBe("session-2");
      // Renewed: nothing is left to try.
      await jest.advanceTimersByTimeAsync(300_000);
      expect(mockRefresh).toHaveBeenCalledTimes(3);
    });

    it.each([
      ["a failing server", answer(503, {})],
      ["too many requests", answer(429, {})],
      ["a page that is not the server's", answer(200, "<html>Log in</html>")],
    ])("takes %s for no answer", async (_name, response) => {
      await expire();
      mockRefresh.mockResolvedValueOnce(response);
      await expect(freshAccessToken()).rejects.toThrow();
      expect(readAccessToken()).toBe("session");
      mockRefresh.mockResolvedValueOnce(renewed(2));
      await expect(freshAccessToken()).resolves.toBe("session-2");
    });

    it("gives up on a request that hangs, and keeps the session", async () => {
      await expire();
      mockRefresh.mockImplementationOnce(
        (_url: string, init: RequestInit) =>
          new Promise((_resolve, reject) =>
            init.signal?.addEventListener("abort", () =>
              reject(new Error("Aborted")),
            ),
          ),
      );
      const asked = expect(freshAccessToken()).rejects.toThrow(
        "Can’t reach the server.",
      );
      await jest.advanceTimersByTimeAsync(20_000);
      await asked;
      expect(readAccessToken()).toBe("session");
    });

    it("starts signed in, from what was stored", async () => {
      await acceptToken("placeholder");
      mockRead.mockImplementation(async (key: string) =>
        key === "ledgermind.renewal"
          ? JSON.stringify({ refreshToken: "renew-1", expiresAt: 1 })
          : "session",
      );
      await expect(restoreSession()).resolves.toBe("session");
      mockRefresh.mockRejectedValueOnce(noConnection());
      await resumeSession();
      expect(readAccessToken()).toBe("session");
    });
  });

  describe("refused by the server", () => {
    it.each([400, 401, 403])("ends the session after %i", async (status) => {
      jest.useFakeTimers({ doNotFake: ["nextTick", "queueMicrotask"] });
      await signIn(900);
      jest.setSystemTime(Date.now() + 901_000);
      mockRefresh.mockResolvedValue(answer(status, { error: "invalid_grant" }));
      await expect(freshAccessToken()).resolves.toBeNull();
      expect(readAccessToken()).toBeNull();
      expect(mockDelete).toHaveBeenCalledWith("ledgermind.renewal");
      await jest.advanceTimersByTimeAsync(300_000);
      expect(mockRefresh).toHaveBeenCalledTimes(1);
    });

    it("ends it when an earlier answer was lost and the token was used", async () => {
      jest.useFakeTimers({ doNotFake: ["nextTick", "queueMicrotask"] });
      await signIn(900);
      jest.setSystemTime(Date.now() + 901_000);
      mockRefresh
        .mockRejectedValueOnce(noConnection())
        .mockResolvedValueOnce(answer(400, { error: "invalid_grant" }));
      await expect(freshAccessToken()).rejects.toThrow();
      expect(readAccessToken()).toBe("session");
      await expect(freshAccessToken()).resolves.toBeNull();
      expect(readAccessToken()).toBeNull();
    });
  });

  it("never has two renewals with one token under way", async () => {
    await signIn(900);
    let settle: (value: unknown) => void = () => undefined;
    mockRefresh.mockReturnValueOnce(new Promise((done) => (settle = done)));
    const asked = [
      renewSession(),
      freshAccessToken(),
      resumeSession(),
      renewSession(),
    ];
    await new Promise((done) => setTimeout(done, 0));
    expect(mockRefresh).toHaveBeenCalledTimes(1);
    settle(renewed(2));
    await Promise.all(asked);
    expect(mockRefresh).toHaveBeenCalledTimes(1);
    expect(readAccessToken()).toBe("session-2");
  });

  it("does not let an old session's renewal touch a newer sign-in", async () => {
    await signIn(900);
    let fail: (reason: unknown) => void = () => undefined;
    mockRefresh.mockReturnValueOnce(
      new Promise((_done, reject) => (fail = reject)),
    );
    const old = renewSession().catch(() => null);
    await acceptToken("other", { refreshToken: "renew-9", expiresAt: 1 });
    mockRefresh.mockResolvedValueOnce(renewed(10));
    await expect(freshAccessToken()).resolves.toBe("session-10");
    fail(noConnection());
    await old;
    expect(readAccessToken()).toBe("session-10");
  });

  it("revokes the refresh token on sign-out", async () => {
    await signIn(900);
    await signOut();
    await Promise.resolve();
    expect(mockRevoke).toHaveBeenCalledWith(
      expect.objectContaining({ token: "renew-1" }),
      expect.anything(),
    );
    expect(readAccessToken()).toBeNull();
  });
});
