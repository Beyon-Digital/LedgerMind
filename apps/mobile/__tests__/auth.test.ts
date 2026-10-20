const mockExchange = jest.fn();
const mockPersist = jest.fn().mockResolvedValue(undefined);

jest.mock("react-native", () => ({ Platform: { OS: "ios" } }));
jest.mock("expo-secure-store", () => ({
  getItemAsync: jest.fn().mockResolvedValue(null),
  setItemAsync: (...args: unknown[]) => mockPersist(...args),
  deleteItemAsync: jest.fn().mockResolvedValue(undefined),
}));
jest.mock("expo-auth-session", () => ({
  makeRedirectUri: () => "ledgermind://",
  exchangeCodeAsync: (...args: unknown[]) => mockExchange(...args),
}));
jest.mock("expo-web-browser", () => ({ maybeCompleteAuthSession: jest.fn() }));
jest.mock("../src/lib/config", () => ({
  authConfigured: () => true,
  runtimeConfig: () => ({
    authIssuerUrl: "https://identity.example",
    authClientId: "ledger-mobile",
    authAudience: "ledger-api",
  }),
}));

import {
  acceptToken,
  exchangeCode,
  onAuthChange,
  readAccessToken,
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
});
