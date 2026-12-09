import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { unprotectedForTest, protectedForTest } from "./session-vault.fake";

// Encryption has its own tests; here the vault resolves in a fixed number of
// microtasks so the tests that count them to see lock admission stay exact.
vi.mock("./session-vault", () => import("./session-vault.fake"));

type SessionModule = typeof import("./auth-session");
type WorkspaceModule = typeof import("./active-workspace");
type Tokens = import("./auth-session").OAuthTokenResponse;

const RECORD = "ledgermind.oauth_session.v1";
const FENCE = "ledgermind.oauth_session_epoch";
const ACCESS = "ledgermind.access_token";
const CHOICE = "ledgermind.active_tenant_id";
const NOW = Date.UTC(2026, 9, 26, 12);
const oldAccess = "synthetic-access-a";
const oldRefresh = "synthetic-refresh-a";
const newAccess = "synthetic-access-b";
const newRefresh = "synthetic-refresh-b";

interface SavedSession {
  id: string;
  accessToken: string;
  refreshToken?: string;
  issuer: string;
  client: string;
  resource: string;
  expiresAt?: number;
  refreshAt?: number;
}
interface SavedRecord {
  version: 1;
  session?: SavedSession;
  rotating?: string;
  pending: Array<{ token: string; hosted: boolean; issuer: string; client: string }>;
}

let auth: SessionModule;
let workspace: WorkspaceModule;
let fetcher = vi.fn();
let originalLocks: PropertyDescriptor | undefined;
const disposers: Array<() => void> = [];

function fifoLocks(): void {
  let tail: Promise<unknown> = Promise.resolve();
  const request = vi.fn((_name: string, _options: unknown, callback: () => Promise<unknown>) => {
    const next = tail.then(callback);
    tail = next.catch(() => undefined);
    return next;
  });
  Object.defineProperty(navigator, "locks", { configurable: true, value: { request } });
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
}

async function load(): Promise<void> {
  auth = await import("./auth-session");
  workspace = await import("./active-workspace");
}

async function signIn(tokens: Partial<Tokens> = {}): Promise<string> {
  await load();
  await auth.acceptWebSession(
    {
      access_token: oldAccess,
      refresh_token: oldRefresh,
      expires_in: 100,
      token_type: "Bearer",
      ...tokens,
    },
    auth.sessionEpoch(),
  );
  return auth.authSessionId()!;
}

function saved(): SavedRecord {
  return JSON.parse(unprotectedForTest(localStorage.getItem(RECORD)!, RECORD)) as SavedRecord;
}

/** Lets what a storage event started (opening the new record) finish. */
async function settle(): Promise<void> {
  for (let i = 0; i < 40; i += 1) await Promise.resolve();
}

function due(): void {
  vi.setSystemTime(NOW + 91_000);
}

function replacement(): Response {
  return Response.json({ access_token: newAccess, refresh_token: newRefresh, expires_in: 100 });
}

function syntheticJwt(claims: Record<string, string>): string {
  // Parsing fixture only: API signature verification is exercised separately.
  const encode = (value: object) =>
    btoa(JSON.stringify(value)).replaceAll("+", "-").replaceAll("/", "_").replace(/=+$/, "");
  return `${encode({ alg: "RS256", typ: "JWT" })}.${encode({
    exp: Math.floor(NOW / 1000) + 1_000,
    ...claims,
  })}.synthetic-signature`;
}

function form(index = 0): URLSearchParams {
  return fetcher.mock.calls[index]?.[1].body as URLSearchParams;
}

async function requested(count = 1): Promise<void> {
  // Wait for async lock admission without advancing token-expiry timers.
  for (let i = 0; i < 300 && fetcher.mock.calls.length < count; i += 1) await Promise.resolve();
  expect(fetcher).toHaveBeenCalledTimes(count);
}

function observe(): void {
  disposers.push(auth.startSessionSync());
}

function selectWorkspace(): void {
  workspace.resolveActiveWorkspace({
    tenant_mappings: [{ tenant_id: "synthetic-workspace-a", label: "Workspace A" }],
    active_tenant_context: "synthetic-workspace-a",
  });
}

/** What another tab leaves behind: its session, and the id it fenced the others with. */
async function otherTab(next: SavedSession | null, id?: string): Promise<void> {
  const record = saved();
  if (next) {
    record.session = next;
    localStorage.setItem(FENCE, id!);
  } else {
    delete record.session;
    localStorage.setItem(FENCE, crypto.randomUUID());
  }
  localStorage.removeItem(ACCESS);
  localStorage.setItem(RECORD, protectedForTest(JSON.stringify(record), RECORD));
  window.dispatchEvent(new StorageEvent("storage", { key: RECORD, storageArea: localStorage }));
  await settle();
}

beforeEach(() => {
  vi.resetModules();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  vi.useFakeTimers();
  vi.setSystemTime(NOW);
  localStorage.clear();
  sessionStorage.clear();
  window.history.replaceState({}, "", "/app/ask");
  window.__LEDGERMIND_CONFIG__ = {
    authIssuerUrl: "https://synthetic-issuer.example",
    authClientId: "synthetic-web-client",
    authAudience: "synthetic-ledger-api",
    local: false,
    desktop: false,
  };
  originalLocks = Object.getOwnPropertyDescriptor(navigator, "locks");
  fifoLocks();
  fetcher = vi.fn().mockRejectedValue(new Error("Unexpected synthetic network request"));
  vi.stubGlobal("fetch", fetcher);
});

afterEach(() => {
  for (const dispose of disposers.splice(0).reverse()) dispose();
  vi.clearAllTimers();
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  if (originalLocks) Object.defineProperty(navigator, "locks", originalLocks);
  else Reflect.deleteProperty(navigator, "locks");
  delete window.__LEDGERMIND_CONFIG__;
});

describe("single-use browser refresh rotation", () => {
  it("serializes concurrent expiry and 401 recovery into one atomic token-pair replacement", async () => {
    const id = await signIn();
    selectWorkspace();
    const response = deferred<Response>();
    fetcher.mockReturnValue(response.promise);
    due();
    const results = Promise.all([
      auth.getValidAccessToken(),
      auth.getValidAccessToken(),
      auth.recoverAccessTokenAfter401(oldAccess, id),
    ]);
    await requested();
    expect(saved().session).toMatchObject({ accessToken: oldAccess, refreshToken: oldRefresh });
    expect(form().get("grant_type")).toBe("refresh_token");
    expect(form().get("refresh_token")).toBe(oldRefresh);
    expect(form().get("client_id")).toBe("synthetic-web-client");
    expect(form().get("resource")).toBe("synthetic-ledger-api");
    response.resolve(replacement());
    await expect(results).resolves.toEqual([newAccess, newAccess, newAccess]);
    expect(fetcher).toHaveBeenCalledOnce();
    expect(saved().session).toMatchObject({ id, accessToken: newAccess, refreshToken: newRefresh });
    expect(saved().rotating).toBeUndefined();
    // The token is no longer copied out of the sealed record.
    expect(localStorage.getItem(ACCESS)).toBeNull();
    expect(workspace.activeTenantId()).toBe("synthetic-workspace-a");
    await expect(auth.recoverAccessTokenAfter401(oldAccess, id)).resolves.toBe(newAccess);
    expect(fetcher).toHaveBeenCalledOnce();
  });

  it("marks a current mutation rejection for the next request without refreshing or replaying it", async () => {
    const id = await signIn();
    fetcher.mockResolvedValue(replacement());
    await auth.noteAccessRejected(oldAccess, id);
    expect(fetcher).not.toHaveBeenCalled();
    await expect(auth.getValidAccessToken()).resolves.toBe(newAccess);
    expect(fetcher).toHaveBeenCalledOnce();
    await auth.noteAccessRejected(oldAccess, id);
    await expect(auth.getValidAccessToken()).resolves.toBe(newAccess);
    expect(fetcher).toHaveBeenCalledOnce();
  });

  it("rejects a rotated JWT belonging to another identity and signs out without retrying", async () => {
    await signIn({
      access_token: syntheticJwt({ sub: "10000000-0000-4000-8000-000000000001" }),
    });
    selectWorkspace();
    fetcher.mockResolvedValue(
      Response.json({
        access_token: syntheticJwt({ sub: "10000000-0000-4000-8000-000000000002" }),
        refresh_token: newRefresh,
        expires_in: 100,
      }),
    );
    due();
    await expect(auth.getValidAccessToken()).rejects.toMatchObject({
      name: "SessionError",
      message: expect.stringMatching(/identity.*changed/i),
    });
    expect(auth.readSessionAccessToken()).toBeNull();
    expect(workspace.activeTenantId()).toBeNull();
    await expect(auth.getValidAccessToken()).resolves.toBeNull();
    expect(fetcher).toHaveBeenCalledOnce();
  });

  it("preserves the session when the canonical identity stays stable across pairwise subject changes", async () => {
    const canonical = "20000000-0000-4000-8000-000000000001";
    const id = await signIn({
      access_token: syntheticJwt({ sub: "synthetic-pairwise-a", central_user_id: canonical }),
    });
    selectWorkspace();
    const rotated = syntheticJwt({ sub: "synthetic-pairwise-b", central_user_id: canonical });
    fetcher.mockResolvedValue(
      Response.json({ access_token: rotated, refresh_token: newRefresh, expires_in: 100 }),
    );
    due();
    await expect(auth.getValidAccessToken()).resolves.toBe(rotated);
    expect(auth.authSessionId()).toBe(id);
    expect(auth.readSessionAccessToken()).toBe(rotated);
    expect(workspace.activeTenantId()).toBe("synthetic-workspace-a");
    expect(saved().session?.refreshToken).toBe(newRefresh);
    expect(fetcher).toHaveBeenCalledOnce();
  });

  it("refreshes an observed session before expiry without waiting for an API request", async () => {
    await signIn();
    fetcher.mockResolvedValue(replacement());
    const notified = vi.fn();
    observe();
    disposers.push(auth.subscribeSession(notified));
    await vi.advanceTimersByTimeAsync(90_000);
    expect(fetcher).toHaveBeenCalledOnce();
    expect(auth.readSessionAccessToken()).toBe(newAccess);
    expect(notified).toHaveBeenCalledOnce();
  });

  it("does not rotate an older session while an authorization callback is being completed", async () => {
    await signIn();
    window.history.replaceState({}, "", "/auth/callback");
    observe();
    await vi.advanceTimersByTimeAsync(101_000);
    expect(fetcher).not.toHaveBeenCalled();
  });

  it("requires reauthentication when cross-tab locking is unavailable", async () => {
    await signIn();
    Object.defineProperty(navigator, "locks", { configurable: true, value: undefined });
    due();
    await expect(auth.getValidAccessToken()).rejects.toThrow(/sign in again/i);
    expect(fetcher).not.toHaveBeenCalled();
    expect(auth.readSessionAccessToken()).toBeNull();
  });

  it("expires access-only sessions without attempting refresh", async () => {
    await signIn({ refresh_token: undefined, expires_in: 1 });
    vi.setSystemTime(NOW + 1_001);
    await expect(auth.getValidAccessToken()).rejects.toThrow(/expired|sign in/i);
    await expect(auth.getValidAccessToken()).resolves.toBeNull();
    expect(fetcher).not.toHaveBeenCalled();
  });

  it("does not resend a refresh token after a saved in-flight marker survives a tab crash", async () => {
    const id = await signIn();
    const record = saved();
    record.rotating = id;
    localStorage.setItem(RECORD, protectedForTest(JSON.stringify(record), RECORD));
    vi.resetModules();
    await load();
    await expect(auth.getValidAccessToken()).rejects.toThrow(/interrupted/i);
    await expect(auth.getValidAccessToken()).resolves.toBeNull();
    expect(fetcher).not.toHaveBeenCalled();
  });

  it.each([
    ["invalid_grant", () => Response.json({ error: "invalid_grant" }, { status: 400 })],
    ["revoked", () => Response.json({ error: "revoked" }, { status: 401 })],
    ["forbidden", () => new Response(null, { status: 403 })],
    ["temporarily unavailable", () => new Response(null, { status: 503 })],
    ["malformed JSON", () => new Response("not JSON", { status: 200 })],
    ["missing access token", () => Response.json({ refresh_token: newRefresh })],
    ["missing successor refresh", () => Response.json({ access_token: newAccess })],
    ["reused refresh", () => Response.json({ access_token: newAccess, refresh_token: oldRefresh })],
  ])("fails closed after %s without a second refresh attempt", async (_name, response) => {
    await signIn();
    fetcher.mockResolvedValue(response());
    due();
    await expect(auth.getValidAccessToken()).rejects.toThrow(/sign in/i);
    await expect(auth.getValidAccessToken()).resolves.toBeNull();
    expect(auth.readSessionAccessToken()).toBeNull();
    expect(fetcher).toHaveBeenCalledOnce();
  });

  it("treats a lost HTTP response as consumed and never retries the family", async () => {
    await signIn();
    fetcher.mockRejectedValue(new TypeError("Synthetic response lost after submission"));
    due();
    await expect(auth.getValidAccessToken()).rejects.toThrow(/could not be confirmed/i);
    await expect(auth.getValidAccessToken()).resolves.toBeNull();
    expect(fetcher).toHaveBeenCalledOnce();
  });

  it("bounds a hung refresh and treats the abort as an unknown outcome", async () => {
    await signIn();
    fetcher.mockImplementation(
      (_input: RequestInfo | URL, init?: RequestInit) =>
        new Promise<Response>((_resolve, reject) => {
          init?.signal?.addEventListener(
            "abort",
            () => reject(new DOMException("Synthetic refresh timeout", "AbortError")),
            { once: true },
          );
        }),
    );
    due();
    const outcome = expect(auth.getValidAccessToken()).rejects.toThrow(/could not be confirmed/i);
    await requested();
    await vi.advanceTimersByTimeAsync(11_000);
    await outcome;
    await expect(auth.getValidAccessToken()).resolves.toBeNull();
    expect(fetcher).toHaveBeenCalledOnce();
  });

  it("keeps its deadline active while a successful refresh response body is stalled", async () => {
    await signIn();
    let bodyController!: ReadableStreamDefaultController<Uint8Array>;
    const response = new Response(
      new ReadableStream<Uint8Array>({
        start(controller) {
          bodyController = controller;
        },
      }),
      { status: 200, headers: { "Content-Type": "application/json" } },
    );
    const readBody = vi.spyOn(response, "json");
    fetcher.mockImplementation((_input: RequestInfo | URL, init?: RequestInit) => {
      init?.signal?.addEventListener(
        "abort",
        () => bodyController.error(new DOMException("Synthetic body timeout", "AbortError")),
        { once: true },
      );
      return Promise.resolve(response);
    });
    due();
    const outcome = expect(auth.getValidAccessToken()).rejects.toThrow(/could not be confirmed/i);
    await requested();
    for (let i = 0; i < 30 && readBody.mock.calls.length === 0; i += 1) await Promise.resolve();
    expect(readBody).toHaveBeenCalledOnce();
    await vi.advanceTimersByTimeAsync(11_000);
    await outcome;
    await expect(auth.getValidAccessToken()).resolves.toBeNull();
    expect(fetcher).toHaveBeenCalledOnce();
  });

  it("sends no refresh when its durable pre-submission marker cannot be saved", async () => {
    await signIn();
    const original = Storage.prototype.setItem;
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(function (this: Storage, key, value) {
      if (key === RECORD) throw new DOMException("Synthetic quota failure", "QuotaExceededError");
      return original.call(this, key, value);
    });
    due();
    await expect(auth.getValidAccessToken()).rejects.toThrow(/could not save/i);
    expect(auth.readSessionAccessToken()).toBeNull();
    expect(fetcher).not.toHaveBeenCalled();
  });
});

describe("session fences and scoped sign-out", () => {
  it("rejects credential POST redirects for both refresh and revocation", async () => {
    await signIn();
    fetcher
      .mockResolvedValueOnce(replacement())
      .mockResolvedValueOnce(new Response(null, { status: 204 }));
    due();
    await auth.getValidAccessToken();
    await auth.endWebSession();
    expect(fetcher).toHaveBeenCalledTimes(2);
    expect(fetcher.mock.calls.map(([url]) => String(url))).toEqual([
      "https://synthetic-issuer.example/oauth/token",
      "https://synthetic-issuer.example/oauth/revoke",
    ]);
    for (const [, options] of fetcher.mock.calls) {
      expect(options.redirect).toBe("error");
      expect(options.credentials).toBe("omit");
      expect(options.cache).toBe("no-store");
    }
  });

  it("rejects late authorization callbacks after logout and after a newer sign-in", async () => {
    await load();
    const originalEpoch = auth.sessionEpoch();
    await auth.acceptWebSession({ access_token: oldAccess }, originalEpoch);
    await expect(auth.acceptWebSession({ access_token: newAccess }, originalEpoch)).rejects.toThrow(
      /superseded/i,
    );
    expect(auth.readSessionAccessToken()).toBe(oldAccess);
    const previousEpoch = auth.sessionEpoch();
    fetcher.mockResolvedValue(new Response(null, { status: 204 }));
    await auth.endWebSession();
    await expect(auth.acceptWebSession({ access_token: newAccess }, previousEpoch)).rejects.toThrow(
      /superseded/i,
    );
    expect(auth.readSessionAccessToken()).toBeNull();
  });

  it("cannot resurrect a logged-out session when a held refresh returns its successor", async () => {
    await signIn();
    const response = deferred<Response>();
    fetcher.mockImplementation((_input: RequestInfo | URL, init?: RequestInit) =>
      (init?.body as URLSearchParams).get("grant_type") === "refresh_token"
        ? response.promise
        : Promise.resolve(new Response(null, { status: 204 })),
    );
    due();
    const rotation = auth.getValidAccessToken();
    await requested();
    const logout = auth.endWebSession();
    expect(auth.readSessionAccessToken()).toBeNull();
    response.resolve(replacement());
    await expect(rotation).resolves.toBeNull();
    await logout;
    expect(auth.readSessionAccessToken()).toBeNull();
    const revoked = fetcher.mock.calls
      .filter(([url]) => String(url).endsWith("/oauth/revoke"))
      .map(([, init]) => (init.body as URLSearchParams).get("token"));
    expect(revoked).toContain(newRefresh);
    expect(saved().pending).toHaveLength(0);
  });

  it("preserves another tab's new login when an older refresh finishes late", async () => {
    await signIn();
    observe();
    const response = deferred<Response>();
    fetcher.mockReturnValue(response.promise);
    due();
    const rotation = auth.getValidAccessToken();
    await requested();
    const replacementId = crypto.randomUUID();
    const replacementSession = {
      ...saved().session!,
      id: replacementId,
      accessToken: "synthetic-other-tab-access",
      refreshToken: "synthetic-other-tab-refresh",
      expiresAt: Date.now() + 100_000,
      refreshAt: Date.now() + 90_000,
    };
    await otherTab(replacementSession, replacementId);
    response.resolve(replacement());
    await expect(rotation).resolves.toBeNull();
    expect(auth.authSessionId()).toBe(replacementId);
    expect(auth.readSessionAccessToken()).toBe(replacementSession.accessToken);
    expect(saved().pending.some((item) => item.token === newRefresh)).toBe(true);
  });

  it("does not let an old queued sign-out erase a newer sign-in admitted by the FIFO lock", async () => {
    await signIn();
    observe();
    const response = deferred<Response>();
    fetcher.mockImplementation((_input: RequestInfo | URL, init?: RequestInit) =>
      (init?.body as URLSearchParams).get("grant_type") === "refresh_token"
        ? response.promise
        : Promise.resolve(new Response(null, { status: 204 })),
    );
    due();
    const rotation = auth.getValidAccessToken();
    await requested();
    const logout = auth.endWebSession();
    const freshAccess = "synthetic-new-login-access";
    const freshRefresh = "synthetic-new-login-refresh";
    const newLogin = auth.acceptWebSession(
      { access_token: freshAccess, refresh_token: freshRefresh, expires_in: 100 },
      auth.sessionEpoch(),
    );
    response.resolve(replacement());
    await expect(rotation).resolves.toBeNull();
    await newLogin;
    const newIdentity = auth.authSessionId();
    selectWorkspace();
    const result = await logout;
    expect(result.endSessionUrl).toBeUndefined();
    expect(auth.authSessionId()).toBe(newIdentity);
    expect(auth.readSessionAccessToken()).toBe(freshAccess);
    expect(workspace.activeTenantId()).toBe("synthetic-workspace-a");
    const revoked = fetcher.mock.calls
      .filter(([url]) => String(url).endsWith("/oauth/revoke"))
      .map(([, init]) => (init.body as URLSearchParams).get("token"));
    expect(revoked).toContain(newRefresh);
    expect(revoked).not.toContain(freshRefresh);
  });

  it("does not resurrect a blocked old record after the logout fence write failed", async () => {
    await signIn();
    observe();
    selectWorkspace();
    const previous = { ...saved().session! };
    const original = Storage.prototype.setItem;
    const writes = vi.spyOn(Storage.prototype, "setItem").mockImplementation(function (
      this: Storage,
      key,
      value,
    ) {
      if (key === FENCE)
        throw new DOMException("Synthetic fence storage failure", "QuotaExceededError");
      return original.call(this, key, value);
    });
    fetcher.mockResolvedValue(new Response(null, { status: 204 }));
    await auth.endWebSession();
    expect(auth.readSessionAccessToken()).toBeNull();
    writes.mockRestore();
    // Another tab's stale write arrives after storage becomes available.
    await otherTab(previous, previous.id);
    expect(auth.authSessionId()).toBeNull();
    expect(auth.readSessionAccessToken()).toBeNull();
    await expect(auth.getValidAccessToken()).resolves.toBeNull();
    expect(workspace.activeTenantId()).toBeNull();
    expect(fetcher).toHaveBeenCalledOnce();
  });

  it("retries a failed revocation without restoring access or requesting all-session logout", async () => {
    await signIn();
    fetcher
      .mockResolvedValueOnce(new Response(null, { status: 503 }))
      .mockResolvedValueOnce(new Response(null, { status: 204 }));
    await expect(auth.endWebSession()).rejects.toThrow(/retry/i);
    expect(auth.readSessionAccessToken()).toBeNull();
    expect(auth.pendingRevocations()).toBe(true);
    await auth.revokePending();
    expect(auth.pendingRevocations()).toBe(false);
    expect(auth.readSessionAccessToken()).toBeNull();
    expect(fetcher).toHaveBeenCalledTimes(2);
    for (let i = 0; i < 2; i += 1) {
      expect(fetcher.mock.calls[i]?.[0]).toBe("https://synthetic-issuer.example/oauth/revoke");
      expect([...form(i).keys()].sort()).toEqual(["client_id", "token"]);
      expect(form(i).get("token")).toBe(oldRefresh);
    }
  });

  it("never sends a pending old-provider credential to a new issuer", async () => {
    await signIn();
    window.__LEDGERMIND_CONFIG__!.authIssuerUrl = "https://synthetic-second-issuer.example";
    await auth.acceptWebSession(
      { access_token: newAccess, refresh_token: newRefresh },
      auth.sessionEpoch(),
    );
    fetcher.mockResolvedValue(new Response(null, { status: 204 }));
    await auth.endWebSession();
    expect(fetcher).toHaveBeenCalledOnce();
    expect(fetcher.mock.calls[0]?.[0]).toBe("https://synthetic-second-issuer.example/oauth/revoke");
    expect(form().get("token")).toBe(newRefresh);
    expect(saved().pending.some((item) => item.token === oldRefresh)).toBe(true);
  });
});

describe("tab notifications and local runtime separation", () => {
  it("clears workspace caches and aborts scoped requests after another tab logs out", async () => {
    await signIn();
    observe();
    selectWorkspace();
    const controller = new AbortController();
    workspace.registerRequestController(controller);
    const changed = vi.fn();
    disposers.push(workspace.onWorkspaceChange(changed));
    const notified = vi.fn();
    disposers.push(auth.subscribeSession(notified));
    await otherTab(null);
    expect(auth.readSessionAccessToken()).toBeNull();
    expect(workspace.activeTenantId()).toBeNull();
    expect(localStorage.getItem(CHOICE)).toBeNull();
    expect(controller.signal.aborted).toBe(true);
    expect(changed).toHaveBeenCalledWith({ switched: true, sessionEnded: true });
    expect(notified).toHaveBeenCalledOnce();
  });

  it("notifies token rotation while keeping the current workspace and scoped requests", async () => {
    const id = await signIn();
    observe();
    selectWorkspace();
    const controller = new AbortController();
    workspace.registerRequestController(controller);
    const notified = vi.fn();
    disposers.push(auth.subscribeSession(notified));
    await otherTab({ ...saved().session!, accessToken: newAccess, refreshToken: newRefresh }, id);
    expect(auth.authSessionId()).toBe(id);
    expect(auth.readSessionAccessToken()).toBe(newAccess);
    expect(workspace.activeTenantId()).toBe("synthetic-workspace-a");
    expect(localStorage.getItem(CHOICE)).toBe("synthetic-workspace-a");
    expect(controller.signal.aborted).toBe(false);
    expect(notified).toHaveBeenCalledOnce();
  });

  it("leaves local and Tauri bearers/workspaces outside web refresh and logout", async () => {
    window.__LEDGERMIND_CONFIG__!.local = true;
    localStorage.setItem(ACCESS, "synthetic-local-api-bearer");
    await load();
    selectWorkspace();
    await expect(auth.getValidAccessToken()).resolves.toBe("synthetic-local-api-bearer");
    await expect(
      auth.recoverAccessTokenAfter401("synthetic-local-api-bearer", auth.authSessionId()),
    ).resolves.toBeNull();
    await auth.noteAccessRejected("synthetic-local-api-bearer", auth.authSessionId());
    await auth.endWebSession();
    expect(auth.readSessionAccessToken()).toBe("synthetic-local-api-bearer");
    expect(localStorage.getItem(ACCESS)).toBe("synthetic-local-api-bearer");
    expect(workspace.activeTenantId()).toBe("synthetic-workspace-a");
    expect(localStorage.getItem(RECORD)).toBeNull();
    expect(fetcher).not.toHaveBeenCalled();
  });
});
