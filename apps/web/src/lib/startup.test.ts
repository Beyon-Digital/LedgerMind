import { afterEach, describe, expect, it, vi } from "vitest";
import { bootstrapLocalSession } from "./auth";
import { loadRuntimeConfig } from "./runtime-config";

function stalledRequest(): void {
  vi.stubGlobal(
    "fetch",
    vi.fn(
      (_url: string, init?: RequestInit) =>
        new Promise((_resolve, reject) => {
          init?.signal?.addEventListener(
            "abort",
            () => reject(new DOMException("Request aborted", "AbortError")),
            { once: true },
          );
        }),
    ),
  );
}

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  localStorage.clear();
  delete window.__LEDGERMIND_CONFIG__;
});

describe("bounded workspace startup", () => {
  it("uses existing configuration when runtime discovery never answers", async () => {
    vi.useFakeTimers();
    window.__LEDGERMIND_CONFIG__ = { apiBaseUrl: "http://127.0.0.1:18102", local: true };
    stalledRequest();
    const pending = loadRuntimeConfig();
    await vi.advanceTimersByTimeAsync(10_000);
    await expect(pending).resolves.toMatchObject({
      apiBaseUrl: "http://127.0.0.1:18102",
      local: true,
    });
  });

  it("clears a stale local bearer when session minting stops responding", async () => {
    vi.useFakeTimers();
    localStorage.setItem("ledgermind.access_token", "synthetic-expired-session");
    stalledRequest();
    const outcome = bootstrapLocalSession().then(
      () => false,
      () => true,
    );
    await vi.advanceTimersByTimeAsync(10_000);
    expect(await outcome).toBe(true);
    expect(localStorage.getItem("ledgermind.access_token")).toBeNull();
  });

  it("accepts the local runtime token contract and clears its deadline", async () => {
    vi.useFakeTimers();
    const captured: { signal?: AbortSignal | null } = {};
    vi.stubGlobal(
      "fetch",
      vi.fn(async (_url: string, init?: RequestInit) => {
        captured.signal = init?.signal;
        return new Response(JSON.stringify({ token: "synthetic-local-session" }), { status: 200 });
      }),
    );
    await bootstrapLocalSession();
    await vi.advanceTimersByTimeAsync(10_000);
    expect(localStorage.getItem("ledgermind.access_token")).toBe("synthetic-local-session");
    expect(captured.signal?.aborted).toBe(false);
  });
});
