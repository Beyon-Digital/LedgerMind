import { afterEach, describe, expect, it, vi } from "vitest";

import { configureClientEnvironment, resetClientEnvironment } from "./env";
import { apiFetch, rawRequest, requestJson } from "./http";

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
}

afterEach(resetClientEnvironment);

describe("authentication waits preserve request scope and cancellation", () => {
  it("registers cancellation and captures tenant/book before waiting for a token", async () => {
    const token = deferred<string>();
    let tenant = "tenant-a";
    const register = vi.fn();
    const release = vi.fn();
    const fetcher = vi.fn().mockResolvedValue(Response.json({ ok: true }));
    const getAccessToken = vi.fn(() => {
      expect(register).toHaveBeenCalledOnce();
      return token.promise;
    });
    configureClientEnvironment({
      apiBaseUrl: "https://ledger.example",
      getTenantId: () => tenant,
      getAccessToken,
      registerAbortController: register,
      releaseAbortController: release,
      fetchImpl: fetcher,
    });
    const headers = { "x-book-id": "book-a" };
    const pending = requestJson(
      "/api/v2/finance/reads/core/journals",
      {},
      { headers },
    );
    await vi.waitFor(() => expect(getAccessToken).toHaveBeenCalledOnce());
    tenant = "tenant-b";
    headers["x-book-id"] = "book-b";
    token.resolve("rotated-access");
    await expect(pending).resolves.toEqual({ ok: true });
    const sent = new Headers(fetcher.mock.calls[0]?.[1].headers);
    expect(sent.get("x-tenant-id")).toBe("tenant-a");
    expect(sent.get("x-book-id")).toBe("book-a");
    expect(sent.get("authorization")).toBe("Bearer rotated-access");
    expect(release).toHaveBeenCalledOnce();
    expect(release).toHaveBeenCalledWith(register.mock.calls[0]?.[0]);
  });

  it("does not send a request when the workspace changes while refresh is pending", async () => {
    const token = deferred<string>();
    let controller!: AbortController;
    const release = vi.fn();
    const getAccessToken = vi.fn(() => token.promise);
    const fetcher = vi.fn();
    configureClientEnvironment({
      apiBaseUrl: "https://ledger.example",
      getTenantId: () => "tenant-a",
      getAccessToken,
      registerAbortController: (value) => {
        controller = value;
      },
      releaseAbortController: release,
      fetchImpl: fetcher,
    });
    const pending = requestJson("/api/v2/finance/reads/core/books");
    const outcome = expect(pending).rejects.toMatchObject({
      name: "AbortError",
    });
    await vi.waitFor(() => expect(getAccessToken).toHaveBeenCalledOnce());
    controller.abort();
    token.resolve("rotated-access");
    await outcome;
    expect(fetcher).not.toHaveBeenCalled();
    expect(release).toHaveBeenCalledOnce();
    expect(release).toHaveBeenCalledWith(controller);
  });

  it.each([requestJson, rawRequest, apiFetch])(
    "releases the registration when authentication rejects before fetch (%#)",
    async (send) => {
      const failure = new Error("Sign in again");
      const release = vi.fn();
      const register = vi.fn();
      const fetcher = vi.fn();
      configureClientEnvironment({
        apiBaseUrl: "https://ledger.example",
        getTenantId: () => "tenant-a",
        getAccessToken: async () => {
          throw failure;
        },
        registerAbortController: register,
        releaseAbortController: release,
        fetchImpl: fetcher,
      });
      await expect(send("/api/v2/finance/reads/core/books", {})).rejects.toBe(
        failure,
      );
      expect(fetcher).not.toHaveBeenCalled();
      expect(release).toHaveBeenCalledOnce();
      expect(release).toHaveBeenCalledWith(register.mock.calls[0]?.[0]);
    },
  );

  it("honors caller cancellation during an async tenant lookup before token lookup", async () => {
    const tenant = deferred<string>();
    const caller = new AbortController();
    const getAccessToken = vi.fn();
    const fetcher = vi.fn();
    const release = vi.fn();
    configureClientEnvironment({
      apiBaseUrl: "https://ledger.example",
      getTenantId: () => tenant.promise,
      getAccessToken,
      releaseAbortController: release,
      fetchImpl: fetcher,
    });
    const pending = requestJson("/read", {}, { signal: caller.signal });
    const outcome = expect(pending).rejects.toMatchObject({
      name: "AbortError",
    });
    caller.abort();
    tenant.resolve("tenant-a");
    await outcome;
    expect(getAccessToken).not.toHaveBeenCalled();
    expect(fetcher).not.toHaveBeenCalled();
    expect(release).toHaveBeenCalledOnce();
  });
});
