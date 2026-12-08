import { sessionFetch } from "../api";

const mockFetch = jest.fn();
const mockSignOut = jest.fn();
let mockToken: string | null = null;

jest.mock("expo/fetch", () => ({
  fetch: (...args: unknown[]) => mockFetch(...args),
}));
jest.mock("../auth", () => ({
  readAccessToken: () => mockToken,
  signOut: () => mockSignOut(),
}));

const call = () => sessionFetch("http://api.test/api/v2/finance/capabilities");

beforeEach(() => {
  jest.clearAllMocks();
  mockToken = "session-1";
});

it("signs out when the current session is rejected, without repeating", async () => {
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
  expect(mockSignOut).not.toHaveBeenCalled();
});
