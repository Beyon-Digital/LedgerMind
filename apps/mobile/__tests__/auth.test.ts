const mockExchange = jest.fn();
const mockPersist = jest.fn().mockResolvedValue(undefined);
const mockRefresh = jest.fn();
const mockRevoke = jest.fn().mockResolvedValue(true);

jest.mock("expo-secure-store", () => ({
  getItemAsync: jest.fn().mockResolvedValue(null),
  setItemAsync: (...args: unknown[]) => mockPersist(...args),
  deleteItemAsync: jest.fn().mockResolvedValue(undefined),
}));
jest.mock("expo-auth-session", () => ({
  makeRedirectUri: () => "ledgermind://",
  exchangeCodeAsync: (...args: unknown[]) => mockExchange(...args),
  refreshAsync: (...args: unknown[]) => mockRefresh(...args),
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

import {
  acceptToken,
  exchangeCode,
  freshAccessToken,
  onAuthChange,
  readAccessToken,
  renewSession,
  signOut,
} from "../src/lib/auth";

beforeEach(async () => {
  await signOut();
  jest.clearAllMocks();
  mockPersist.mockResolvedValue(undefined);
});

describe("native authentication", () => {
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
    mockRefresh.mockResolvedValue({
      accessToken: "session-2",
      refreshToken: "renew-2",
      expiresIn: 900,
    });
    await expect(
      Promise.all([freshAccessToken(), freshAccessToken()]),
    ).resolves.toEqual(["session-2", "session-2"]);
    expect(mockRefresh).toHaveBeenCalledTimes(1);
    expect(mockRefresh).toHaveBeenCalledWith(
      expect.objectContaining({ refreshToken: "renew-1" }),
      expect.anything(),
    );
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

  it("never sends a used refresh token again", async () => {
    await signIn(900);
    mockRefresh.mockRejectedValue(new Error("offline"));
    await expect(renewSession()).resolves.toBeNull();
    await expect(renewSession()).resolves.toBeNull();
    expect(mockRefresh).toHaveBeenCalledTimes(1);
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
