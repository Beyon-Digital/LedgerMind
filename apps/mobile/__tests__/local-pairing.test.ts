import { QueryClient } from "@tanstack/react-query";

const mockSecure = new Map<string, string>();
const mockPrefs = new Map<string, string>();
const mockFetch = jest.fn();
const mockSave = jest.fn(async (key: string, value: string) => {
  mockSecure.set(key, value);
});
const mockRead = jest.fn(async (key: string) => mockSecure.get(key) ?? null);
const mockSavePreference = jest.fn(async (key: string, value: string) => {
  mockPrefs.set(key, value);
});

jest.mock("expo-secure-store", () => ({
  getItemAsync: (key: string) => mockRead(key),
  setItemAsync: (key: string, value: string) => mockSave(key, value),
  deleteItemAsync: jest.fn(async (key: string) => {
    mockSecure.delete(key);
  }),
}));
jest.mock("@react-native-async-storage/async-storage", () => ({
  getItem: jest.fn(async (key: string) => mockPrefs.get(key) ?? null),
  setItem: (key: string, value: string) => mockSavePreference(key, value),
  removeItem: jest.fn(async (key: string) => {
    mockPrefs.delete(key);
  }),
}));
jest.mock("expo/fetch", () => ({
  fetch: (...args: unknown[]) => mockFetch(...args),
}));
jest.mock("expo-auth-session", () => ({
  makeRedirectUri: () => "ledgermind://",
  ResponseType: { Code: "code" },
}));
jest.mock("expo-web-browser", () => ({ maybeCompleteAuthSession: jest.fn() }));
jest.mock("expo-constants", () => ({
  expoConfig: { extra: { apiBaseUrl: "https://hosted.example" } },
}));

import {
  acceptToken,
  onAuthChange,
  readAccessToken,
  restoreSession,
  signOut,
} from "../src/lib/auth";
import { runtimeConfig, setLocalServerUrl } from "../src/lib/config";
import {
  pairLocalServer,
  rememberedLocalServer,
} from "../src/lib/local-pairing";
import { bindWorkspaceCache } from "../src/lib/query";
import {
  activeTenantId,
  registerRequestController,
  resolveActiveWorkspace,
} from "../src/lib/workspace";

const server = "http://192.168.1.10:8482";
const secretKey = "ledgermind.access_token";
const preferenceKey = "ledgermind.local_server_url";
const session = {
  token: "local.jwt.session",
  tenant_id: "bb6cc5a0-51ac-46c8-ae84-1eb3f882092b",
  user_id: "c94dbdb7-c131-41eb-881c-cf03db63405d",
};
const response = (status: number, body: unknown = session) => ({
  status,
  ok: status >= 200 && status < 300,
  text: async () => JSON.stringify(body),
});

beforeEach(async () => {
  await signOut();
  mockSecure.clear();
  mockPrefs.clear();
  jest.clearAllMocks();
  mockSave.mockImplementation(async (key, value) => {
    mockSecure.set(key, value);
  });
  mockRead.mockImplementation(async (key) => mockSecure.get(key) ?? null);
  mockSavePreference.mockImplementation(async (key, value) => {
    mockPrefs.set(key, value);
  });
  mockFetch.mockResolvedValue(response(200));
});

it("pairs once without an existing bearer and clears every old server cache", async () => {
  await acceptToken("old-server-session");
  resolveActiveWorkspace({
    tenant_mappings: [{ tenant_id: "old", label: "Old" }],
  });
  const controller = new AbortController();
  registerRequestController(controller);
  const client = new QueryClient();
  client.setQueryData(["lm", "old", "accounts"], ["old rows"]);
  client.setQueryData(["session", "tenants"], ["old membership"]);
  client.setQueryData(["other-client-cache"], "old");
  const unbind = bindWorkspaceCache(client);
  await pairLocalServer(`${server}/`, "one-time-code");
  expect(mockFetch).toHaveBeenCalledTimes(1);
  expect(mockFetch).toHaveBeenCalledWith(
    `${server}/api/v1/local/pair`,
    expect.objectContaining({
      method: "POST",
      credentials: "omit",
      redirect: "error",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ code: "one-time-code" }),
    }),
  );
  expect(readAccessToken()).toBe(session.token);
  expect(runtimeConfig().apiBaseUrl).toBe(server);
  expect(activeTenantId()).toBeNull();
  expect(controller.signal.aborted).toBe(true);
  expect(client.getQueryCache().getAll()).toHaveLength(0);
  expect(mockPrefs.get(preferenceKey)).toBe(server);
  const stored = JSON.parse(mockSecure.get(secretKey)!);
  expect(stored).toEqual({ kind: "local-pair-v1", server, session });
  expect(JSON.stringify([...mockPrefs])).not.toContain(session.token);
  expect(JSON.stringify([...mockPrefs])).not.toContain("one-time-code");
  unbind();
});

it.each([400, 401, 403, 429, 500])(
  "does not retain a token or endpoint after failed pairing (%s)",
  async (status) => {
    mockFetch.mockResolvedValue(response(status, { token: "must-not-store" }));
    await expect(pairLocalServer(server, "one-time-code")).rejects.toThrow();
    expect(mockFetch).toHaveBeenCalledTimes(1);
    expect(readAccessToken()).toBeNull();
    expect(runtimeConfig().apiBaseUrl).toBe("https://hosted.example");
    expect(mockSecure.has(secretKey)).toBe(false);
    expect(mockPrefs.has(preferenceKey)).toBe(false);
  },
);

it("rejects invalid URLs and blank codes before any request or preference write", async () => {
  await expect(
    pairLocalServer("https://remote.example", "code"),
  ).rejects.toThrow("local server address");
  await expect(pairLocalServer(server, "  ")).rejects.toThrow("pairing code");
  await expect(
    pairLocalServer(`${server}/?token=secret`, "code"),
  ).rejects.toThrow("local server address");
  expect(mockFetch).not.toHaveBeenCalled();
  expect(mockSave).not.toHaveBeenCalled();
  expect(mockSavePreference).not.toHaveBeenCalled();
});

it("rejects malformed sessions without trusting a successful HTTP status", async () => {
  mockFetch.mockResolvedValue(
    response(200, { ...session, tenant_id: "not-an-id" }),
  );
  await expect(pairLocalServer(server, "one-time-code")).rejects.toThrow(
    "invalid pairing session",
  );
  expect(mockSecure.has(secretKey)).toBe(false);
  expect(mockPrefs.has(preferenceKey)).toBe(false);
  expect(readAccessToken()).toBeNull();
});

it("never enables pairing or restores its secure envelope in a release build", async () => {
  await pairLocalServer(server, "one-time-code");
  const previousDev = __DEV__;
  Object.defineProperty(globalThis, "__DEV__", {
    value: false,
    writable: true,
    configurable: true,
  });
  try {
    await expect(pairLocalServer(server, "another-code")).rejects.toThrow(
      "development builds only",
    );
    expect(await restoreSession()).toBeNull();
    expect(runtimeConfig().apiBaseUrl).toBe("https://hosted.example");
    expect(await rememberedLocalServer()).toBeNull();
  } finally {
    Object.defineProperty(globalThis, "__DEV__", {
      value: previousDev,
      writable: true,
      configurable: true,
    });
  }
});

it("rolls back the address when secure persistence fails", async () => {
  mockPrefs.set(preferenceKey, "http://192.168.1.11:8482");
  mockSave.mockRejectedValueOnce(new Error("native storage error"));
  await expect(pairLocalServer(server, "one-time-code")).rejects.toThrow(
    "save this connection securely",
  );
  expect(readAccessToken()).toBeNull();
  expect(runtimeConfig().apiBaseUrl).toBe("https://hosted.example");
  expect(mockSecure.has(secretKey)).toBe(false);
  expect(mockPrefs.get(preferenceKey)).toBe("http://192.168.1.11:8482");
});

it("does not persist a token when preferences cannot be saved", async () => {
  mockSavePreference.mockRejectedValueOnce(
    new Error("native preferences error"),
  );
  await expect(pairLocalServer(server, "one-time-code")).rejects.toThrow(
    "save connection preferences",
  );
  expect(mockSave).not.toHaveBeenCalled();
  expect(readAccessToken()).toBeNull();
  expect(runtimeConfig().apiBaseUrl).toBe("https://hosted.example");
});

it("restores the endpoint from SecureStore before exposing its token, ignoring a changed preference", async () => {
  await pairLocalServer(server, "one-time-code");
  mockPrefs.set(preferenceKey, "http://192.168.1.99:9999");
  setLocalServerUrl(null);
  const observed: string[] = [];
  const off = onAuthChange(() => {
    observed.push(runtimeConfig().apiBaseUrl);
  });
  expect(await restoreSession()).toBe(session.token);
  expect(observed).toEqual([server]);
  expect(runtimeConfig().apiBaseUrl).toBe(server);
  expect(await rememberedLocalServer()).toBe("http://192.168.1.99:9999");
  off();
});

it("a pairing response arriving after sign-out cannot reopen the session", async () => {
  let complete!: (value: ReturnType<typeof response>) => void;
  mockFetch.mockReturnValue(
    new Promise((resolve) => {
      complete = resolve;
    }),
  );
  const attempt = pairLocalServer(server, "one-time-code");
  await signOut();
  complete(response(200));
  await expect(attempt).rejects.toThrow("Sign-in changed");
  expect(readAccessToken()).toBeNull();
  expect(mockSecure.has(secretKey)).toBe(false);
  expect(mockPrefs.has(preferenceKey)).toBe(false);
  expect(runtimeConfig().apiBaseUrl).toBe("https://hosted.example");
});

it("sign-out removes the secure envelope and prevents restore from reopening it", async () => {
  await pairLocalServer(server, "one-time-code");
  const client = new QueryClient();
  client.setQueryData(["session", "tenants"], ["membership"]);
  const off = bindWorkspaceCache(client);
  await signOut();
  expect(await restoreSession()).toBeNull();
  expect(readAccessToken()).toBeNull();
  expect(mockSecure.has(secretKey)).toBe(false);
  expect(runtimeConfig().apiBaseUrl).toBe("https://hosted.example");
  expect(client.getQueryCache().getAll()).toHaveLength(0);
  off();
});
