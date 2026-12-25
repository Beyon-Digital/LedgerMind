import { sessionFetch } from "../api";

const mockFetch = jest.fn();
const mockSignOut = jest.fn();
const mockFresh = jest.fn();
const mockRenew = jest.fn();
let mockToken: string | null = null;

jest.mock("expo/fetch", () => ({
  fetch: (...args: unknown[]) => mockFetch(...args),
}));
jest.mock("../auth", () => ({
  readAccessToken: () => mockToken,
  freshAccessToken: () => mockFresh(),
  renewSession: () => mockRenew(),
  signOut: () => mockSignOut(),
}));

const URL = "http://api.test/api/v2/finance/capabilities";
const call = (method = "GET") =>
  sessionFetch(URL, {
    method,
    headers: { Authorization: "Bearer session-1" },
  });
const sentToken = (index: number) =>
  new Headers((mockFetch.mock.calls[index][1] as RequestInit).headers).get(
    "authorization",
  );

beforeEach(() => {
  jest.clearAllMocks();
  mockToken = "session-1";
  mockFresh.mockImplementation(async () => mockToken);
  mockRenew.mockResolvedValue(null);
});

it("sends the renewed token when the old one was about to run out", async () => {
  mockFresh.mockImplementation(async () => (mockToken = "session-2"));
  mockFetch.mockResolvedValue({ status: 200 });
  await call();
  expect(sentToken(0)).toBe("Bearer session-2");
});

it("renews after a rejected read and asks again once", async () => {
  mockRenew.mockImplementation(async () => (mockToken = "session-2"));
  mockFetch
    .mockResolvedValueOnce({ status: 401 })
    .mockResolvedValueOnce({ status: 200 });
  await expect(call()).resolves.toEqual({ status: 200 });
  expect(sentToken(1)).toBe("Bearer session-2");
  expect(mockSignOut).not.toHaveBeenCalled();
});

it("never repeats a rejected write", async () => {
  mockRenew.mockImplementation(async () => (mockToken = "session-2"));
  mockFetch.mockResolvedValue({ status: 401 });
  await expect(call("POST")).resolves.toEqual({ status: 401 });
  expect(mockFetch).toHaveBeenCalledTimes(1);
  expect(mockSignOut).not.toHaveBeenCalled();
});

it("signs out when the session cannot be renewed", async () => {
  mockFetch.mockResolvedValue({ status: 401 });
  await expect(call()).resolves.toEqual({ status: 401 });
  expect(mockSignOut).toHaveBeenCalledTimes(1);
  expect(mockFetch).toHaveBeenCalledTimes(1);
});

it("keeps the session on any other answer", async () => {
  for (const status of [200, 403, 500]) {
    mockFetch.mockResolvedValue({ status });
    await call();
  }
  expect(mockRenew).not.toHaveBeenCalled();
  expect(mockSignOut).not.toHaveBeenCalled();
});

it("says the server is unreachable in plain words", async () => {
  mockFetch.mockRejectedValue(new Error("UnexpectedException (Promise.swift)"));
  await expect(call()).rejects.toThrow("Can't reach the server.");
  expect(mockSignOut).not.toHaveBeenCalled();
});

it("keeps a newer session when an older request is rejected", async () => {
  mockFetch.mockImplementation(async () => {
    mockToken = "session-2";
    return { status: 401 };
  });
  await call();
  expect(mockRenew).not.toHaveBeenCalled();
  expect(mockSignOut).not.toHaveBeenCalled();
});

it("sends nothing with a session that has run out and cannot be renewed yet", async () => {
  mockFresh.mockRejectedValue(new TypeError("Can’t reach the server."));
  await expect(call("POST")).rejects.toThrow("Can’t reach the server.");
  expect(mockFetch).not.toHaveBeenCalled();
  expect(mockSignOut).not.toHaveBeenCalled();
});

it("does not sign out when a rejected session could not be renewed for lack of an answer", async () => {
  mockRenew.mockRejectedValue(new TypeError("Can’t reach the server."));
  mockFetch.mockResolvedValue({ status: 401 });
  await expect(call()).rejects.toThrow("Can’t reach the server.");
  expect(mockSignOut).not.toHaveBeenCalled();
});
