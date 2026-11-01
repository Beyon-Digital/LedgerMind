import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const session = vi.hoisted(() => ({
  id: "session-a" as string | null,
  recover: vi.fn(),
  rejected: vi.fn(),
}));

vi.mock("./auth-session", () => ({
  authSessionId: () => session.id,
  recoverAccessTokenAfter401: session.recover,
  noteAccessRejected: session.rejected,
}));

import {
  configureClientEnvironment,
  resetClientEnvironment,
  financeV2Api,
} from "@finops/api-client";

import { sessionFetch } from "./session-fetch";

const url = "https://ledger.example/api/v2/finance/reads/core/journals";

function unauthorized(): Response {
  return Response.json(
    { error: { code: "UNAUTHENTICATED", reason: "expired", next_action: "sign in" } },
    { status: 401 },
  );
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
}

beforeEach(() => {
  session.id = "session-a";
  session.recover.mockReset().mockResolvedValue("new-access");
  session.rejected.mockReset().mockResolvedValue(undefined);
});

afterEach(() => {
  resetClientEnvironment();
  vi.unstubAllGlobals();
});

describe("session-aware API fetch", () => {
  it.each(["GET", "HEAD"])(
    "retries one rejected %s with the same scope and signal",
    async (method) => {
      const response = Response.json({ ok: true });
      const fetcher = vi.fn().mockResolvedValueOnce(unauthorized()).mockResolvedValueOnce(response);
      vi.stubGlobal("fetch", fetcher);
      const controller = new AbortController();
      const headers = new Headers({
        authorization: "Bearer old-access",
        "x-tenant-id": "tenant-a",
        "x-book-id": "book-a",
        "last-event-id": "7",
      });
      const pending = sessionFetch(url, {
        method,
        headers,
        signal: controller.signal,
        cache: "no-store",
      });
      headers.set("x-tenant-id", "tenant-b");
      await expect(pending).resolves.toBe(response);
      expect(session.recover).toHaveBeenCalledOnce();
      expect(session.recover).toHaveBeenCalledWith("old-access", "session-a");
      expect(fetcher).toHaveBeenCalledTimes(2);
      for (const [input, init] of fetcher.mock.calls) {
        expect(input).toBe(url);
        expect(init.method).toBe(method);
        expect(init.signal).toBe(controller.signal);
        expect(init.cache).toBe("no-store");
        expect(new Headers(init.headers).get("x-tenant-id")).toBe("tenant-a");
        expect(new Headers(init.headers).get("x-book-id")).toBe("book-a");
        expect(new Headers(init.headers).get("last-event-id")).toBe("7");
      }
      expect(new Headers(fetcher.mock.calls[0]?.[1].headers).get("authorization")).toBe(
        "Bearer old-access",
      );
      expect(new Headers(fetcher.mock.calls[1]?.[1].headers).get("authorization")).toBe(
        "Bearer new-access",
      );
    },
  );

  it("returns a second 401 without another refresh or retry", async () => {
    const second = unauthorized();
    const fetcher = vi.fn().mockResolvedValueOnce(unauthorized()).mockResolvedValueOnce(second);
    vi.stubGlobal("fetch", fetcher);
    await expect(
      sessionFetch(url, { headers: { authorization: "Bearer old-access" } }),
    ).resolves.toBe(second);
    expect(fetcher).toHaveBeenCalledTimes(2);
    expect(session.recover).toHaveBeenCalledOnce();
  });

  it("keeps the URL captured before a refresh wait even if its caller mutates a URL object", async () => {
    const recovery = deferred<string>();
    session.recover.mockReturnValue(recovery.promise);
    const fetcher = vi
      .fn()
      .mockResolvedValueOnce(unauthorized())
      .mockResolvedValueOnce(new Response(null));
    vi.stubGlobal("fetch", fetcher);
    const target = new URL(url);
    const pending = sessionFetch(target, { headers: { authorization: "Bearer old-access" } });
    await vi.waitFor(() => expect(session.recover).toHaveBeenCalledOnce());
    target.pathname = "/different-scope";
    recovery.resolve("new-access");
    await pending;
    expect(fetcher.mock.calls.map(([input]) => input)).toEqual([url, url]);
  });

  it("honors a Request object's mutation method without replaying it", async () => {
    const response = unauthorized();
    const fetcher = vi.fn().mockResolvedValue(response);
    vi.stubGlobal("fetch", fetcher);
    const request = new Request(url, {
      method: "POST",
      headers: { authorization: "Bearer old-access" },
      body: "original-command",
    });
    await expect(sessionFetch(request)).resolves.toBe(response);
    expect(fetcher.mock.calls[0]?.[0]).toBe(request);
    expect(fetcher).toHaveBeenCalledOnce();
    expect(session.rejected).toHaveBeenCalledWith("old-access", "session-a");
    expect(session.recover).not.toHaveBeenCalled();
  });

  it.each(["POST", "PUT", "PATCH", "DELETE"])(
    "never replays a rejected %s body",
    async (method) => {
      const response = unauthorized();
      const fetcher = vi.fn().mockResolvedValue(response);
      vi.stubGlobal("fetch", fetcher);
      const body = new Blob(["synthetic upload or financial command"]);
      await expect(
        sessionFetch(url, { method, headers: { authorization: "Bearer old-access" }, body }),
      ).resolves.toBe(response);
      expect(fetcher).toHaveBeenCalledOnce();
      expect(fetcher.mock.calls[0]?.[1].body).toBe(body);
      expect(session.rejected).toHaveBeenCalledOnce();
      expect(session.rejected).toHaveBeenCalledWith("old-access", "session-a");
      expect(session.recover).not.toHaveBeenCalled();
    },
  );

  it("keeps a mutation 401 out of financial network recovery even when session bookkeeping fails", async () => {
    session.rejected.mockRejectedValue(new TypeError("storage unavailable"));
    const fetcher = vi.fn().mockResolvedValue(unauthorized());
    vi.stubGlobal("fetch", fetcher);
    configureClientEnvironment({
      apiBaseUrl: "https://ledger.example",
      getAccessToken: () => "old-access",
      getTenantId: () => "tenant-a",
      fetchImpl: sessionFetch,
    });
    await expect(
      financeV2Api.commandWithRecovery("journal.post", {}, "original-key"),
    ).rejects.toMatchObject({ status: 401, kind: "unauthenticated" });
    expect(fetcher).toHaveBeenCalledOnce();
    expect(session.recover).not.toHaveBeenCalled();
  });

  it("preserves the original readable 401 when refresh has an ambiguous failure", async () => {
    session.recover.mockRejectedValue(new TypeError("refresh response lost"));
    const response = unauthorized();
    const fetcher = vi.fn().mockResolvedValue(response);
    vi.stubGlobal("fetch", fetcher);
    const result = await sessionFetch(url, { headers: { authorization: "Bearer old-access" } });
    expect(result).toBe(response);
    expect(await result.json()).toMatchObject({ error: { code: "UNAUTHENTICATED" } });
    expect(fetcher).toHaveBeenCalledOnce();
  });

  it.each([null, "session-b"])(
    "does not recover or retry an old response after session changes to %s",
    async (nextId) => {
      const result = deferred<Response>();
      const fetcher = vi.fn().mockReturnValue(result.promise);
      vi.stubGlobal("fetch", fetcher);
      const pending = sessionFetch(url, { headers: { authorization: "Bearer old-access" } });
      session.id = nextId;
      const response = unauthorized();
      result.resolve(response);
      await expect(pending).resolves.toBe(response);
      expect(session.recover).not.toHaveBeenCalled();
      expect(session.rejected).not.toHaveBeenCalled();
      expect(fetcher).toHaveBeenCalledOnce();
    },
  );

  it("does not send the retry after another account replaces a pending refresh", async () => {
    const recovery = deferred<string>();
    session.recover.mockReturnValue(recovery.promise);
    const response = unauthorized();
    const fetcher = vi.fn().mockResolvedValue(response);
    vi.stubGlobal("fetch", fetcher);
    const pending = sessionFetch(url, { headers: { authorization: "Bearer old-access" } });
    await vi.waitFor(() => expect(session.recover).toHaveBeenCalledOnce());
    session.id = "session-b";
    recovery.resolve("stale-rotation");
    await expect(pending).resolves.toBe(response);
    expect(fetcher).toHaveBeenCalledOnce();
  });

  it("honors cancellation while recovery is pending without sending a retry", async () => {
    const recovery = deferred<string>();
    session.recover.mockReturnValue(recovery.promise);
    const fetcher = vi.fn().mockResolvedValue(unauthorized());
    vi.stubGlobal("fetch", fetcher);
    const controller = new AbortController();
    const pending = sessionFetch(url, {
      headers: { authorization: "Bearer old-access" },
      signal: controller.signal,
    });
    const outcome = expect(pending).rejects.toMatchObject({ name: "AbortError" });
    await vi.waitFor(() => expect(session.recover).toHaveBeenCalledOnce());
    controller.abort();
    recovery.resolve("new-access");
    await outcome;
    expect(fetcher).toHaveBeenCalledOnce();
  });

  it.each([403, 500])("does not refresh a %s response", async (status) => {
    const response = new Response(null, { status });
    const fetcher = vi.fn().mockResolvedValue(response);
    vi.stubGlobal("fetch", fetcher);
    await expect(
      sessionFetch(url, { headers: { authorization: "Bearer old-access" } }),
    ).resolves.toBe(response);
    expect(session.recover).not.toHaveBeenCalled();
    expect(session.rejected).not.toHaveBeenCalled();
  });

  it("does not refresh an anonymous 401", async () => {
    const response = unauthorized();
    const fetcher = vi.fn().mockResolvedValue(response);
    vi.stubGlobal("fetch", fetcher);
    await expect(sessionFetch(url)).resolves.toBe(response);
    expect(session.recover).not.toHaveBeenCalled();
    expect(session.rejected).not.toHaveBeenCalled();
  });
});
