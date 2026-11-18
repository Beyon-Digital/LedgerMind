import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  AUTH_CHANNEL,
  clearLocalSession,
  completeSignIn,
  endSessionUrl,
  getAccessToken,
  isSignedOutCallback,
  listenForRemoteSignOut,
  onSessionCleared,
  signOut,
  takeUnconfirmedNotice,
  buildAuthorizationUrl,
  useAuthPhase,
} from "./auth";

const ACCESS = "access-secret-AAA";
const ID = "id-token-BBB";
const REFRESH = "refresh-secret-CCC";
const API = "http://localhost:8101";
const ISSUER = "http://127.0.0.1:8001";

interface Call {
  url: string;
  method: string;
  headers: Record<string, string>;
  body: URLSearchParams | null;
  /** Whether the access token was still in sessionStorage when the request was made. */
  storedAtCall: boolean;
}

interface FakeNetwork {
  calls: Call[];
  respond: (call: Call) => Response | Promise<Response>;
}

function installFetch(respond: FakeNetwork["respond"] = () => new Response(null, { status: 200 })) {
  const network: FakeNetwork = { calls: [], respond };
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const call: Call = {
        url: String(input),
        method: init?.method ?? "GET",
        headers: Object.fromEntries(new Headers(init?.headers).entries()),
        body:
          typeof init?.body === "string" || init?.body instanceof URLSearchParams
            ? new URLSearchParams(String(init.body))
            : null,
        storedAtCall: window.sessionStorage.getItem("ledgermind.admin.access_token") !== null,
      };
      network.calls.push(call);
      return network.respond(call);
    }),
  );
  return network;
}

/** Sign in through the real code exchange so every token is stored the way production stores it. */
async function signIn(tokens: { id?: string | null; refresh?: string | null } = {}) {
  const url = new URL(await buildAuthorizationUrl());
  const state = url.searchParams.get("state") ?? "";
  const body = {
    access_token: ACCESS,
    ...(tokens.id === null ? {} : { id_token: tokens.id ?? ID }),
    ...(tokens.refresh === null ? {} : { refresh_token: tokens.refresh ?? REFRESH }),
  };
  vi.stubGlobal(
    "fetch",
    vi.fn(async () => new Response(JSON.stringify(body), { status: 200 })),
  );
  await completeSignIn(`?code=c&state=${state}`);
}

const adminRevoke = (c: Call) => c.url === `${API}/api/v2/admin/session/revoke`;
const providerRevoke = (c: Call) => c.url === `${ISSUER}/oauth/revoke`;

let assigned: { url: string; stateAtNavigation: Record<string, string | null> }[] = [];

beforeEach(async () => {
  const { setLocationAssign } = await import("./auth");
  assigned = [];
  setLocationAssign((url) => {
    assigned.push({
      url,
      stateAtNavigation: {
        access: window.sessionStorage.getItem("ledgermind.admin.access_token"),
        id: window.sessionStorage.getItem("ledgermind.admin.id_token"),
        verifier: window.sessionStorage.getItem("ledgermind.admin.pkce_verifier"),
        state: window.sessionStorage.getItem("ledgermind.admin.oauth_state"),
        expired: window.sessionStorage.getItem("ledgermind.admin.session_expired"),
      },
    });
  });
  clearLocalSession();
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("sign-out sequence", () => {
  it("revokes at the API, then at the provider for each token, then clears, then ends the session", async () => {
    await signIn();
    const cleared = vi.fn(() => {
      // The query cache is cleared in the same step, before any navigation.
      expect(assigned).toHaveLength(0);
    });
    const off = onSessionCleared(cleared);
    const network = installFetch();

    const result = await signOut();
    off();

    expect(network.calls.map((c) => `${c.method} ${c.url}`)).toEqual([
      `POST ${API}/api/v2/admin/session/revoke`,
      `POST ${ISSUER}/oauth/revoke`,
      `POST ${ISSUER}/oauth/revoke`,
    ]);

    const [api, accessRevoke, refreshRevoke] = network.calls;
    expect(api?.headers.authorization).toBe(`Bearer ${ACCESS}`);
    expect(api?.body).toBeNull();

    expect(accessRevoke?.headers["content-type"]).toBe("application/x-www-form-urlencoded");
    expect(Object.fromEntries(accessRevoke?.body ?? [])).toEqual({
      token: ACCESS,
      token_type_hint: "access_token",
      client_id: "ledgermind-admin-local",
    });
    expect(Object.fromEntries(refreshRevoke?.body ?? [])).toEqual({
      token: REFRESH,
      token_type_hint: "refresh_token",
      client_id: "ledgermind-admin-local",
    });
    // Revocation happens while the session still exists; clearing comes after.
    expect(network.calls.every((c) => c.storedAtCall)).toBe(true);
    expect(cleared).toHaveBeenCalledTimes(1);
    expect(result).toEqual({ revocationConfirmed: true, redirected: true });
  });

  it("navigates to end_session with the ID token as the only token, after local state is gone", async () => {
    await signIn();
    installFetch();
    await signOut();

    expect(assigned).toHaveLength(1);
    const target = new URL(assigned[0]?.url ?? "");
    expect(target.origin + target.pathname).toBe(`${ISSUER}/oauth/end_session`);
    expect(Object.fromEntries(target.searchParams)).toEqual({
      id_token_hint: ID,
      post_logout_redirect_uri: `${window.location.origin}/auth/callback`,
      state: "signed-out",
    });
    expect(assigned[0]?.url).not.toContain(ACCESS);
    expect(assigned[0]?.url).not.toContain(REFRESH);
    expect(assigned[0]?.url).toBe(endSessionUrl(ID));
    // Nothing was left behind by the time the browser left.
    expect(assigned[0]?.stateAtNavigation).toEqual({
      access: null,
      id: null,
      verifier: null,
      state: null,
      expired: null,
    });
  });

  it("clears memory and every sessionStorage key, including a pending PKCE round trip", async () => {
    await signIn();
    window.sessionStorage.setItem("ledgermind.admin.session_expired", "1");
    await buildAuthorizationUrl();
    installFetch();

    await signOut();

    expect(getAccessToken()).toBeNull();
    expect(window.sessionStorage.length).toBe(0);
    expect(window.localStorage.getItem("ledgermind.admin.access_token")).toBeNull();
  });

  it("keeps a refresh token out of storage and revokes it from memory", async () => {
    await signIn();
    expect(JSON.stringify({ ...window.sessionStorage })).not.toContain(REFRESH);
    const network = installFetch();
    await signOut();
    expect(network.calls.some((c) => c.body?.get("token") === REFRESH)).toBe(true);
  });

  it("skips the refresh revoke when the token response had none", async () => {
    await signIn({ refresh: null });
    const network = installFetch();
    await signOut();
    expect(network.calls.filter(providerRevoke)).toHaveLength(1);
  });

  it("shows the signed-out screen directly when there is no ID token", async () => {
    await signIn({ id: null });
    installFetch();
    const phase = renderHook(() => useAuthPhase());

    let result: Awaited<ReturnType<typeof signOut>> | undefined;
    await act(async () => {
      result = await signOut();
    });

    expect(result?.redirected).toBe(false);
    expect(assigned).toHaveLength(0);
    expect(phase.result.current).toBe("signed-out");
    expect(getAccessToken()).toBeNull();
  });

  it("reports signing-out while revocation is pending and hides the token at once", async () => {
    await signIn();
    let open: () => void = () => undefined;
    const gate = new Promise<void>((resolve) => (open = resolve));
    installFetch(async () => {
      await gate;
      return new Response(null, { status: 204 });
    });
    const phase = renderHook(() => useAuthPhase());

    let run: Promise<unknown> | undefined;
    act(() => {
      run = signOut();
    });
    expect(phase.result.current).toBe("signing-out");
    expect(getAccessToken()).toBeNull();

    open();
    await act(async () => {
      await run;
    });
    expect(phase.result.current).not.toBe("signing-out");
  });
});

describe("failure tolerance", () => {
  it("still signs out and redirects when every request fails, and flags the unconfirmed revocation", async () => {
    await signIn();
    installFetch(() => {
      throw new TypeError("Failed to fetch");
    });

    const result = await signOut();

    expect(result).toEqual({ revocationConfirmed: false, redirected: true });
    expect(getAccessToken()).toBeNull();
    expect(window.sessionStorage.getItem("ledgermind.admin.access_token")).toBeNull();
    expect(assigned).toHaveLength(1);
    // The flag survives the redirect so the signed-out screen can show the toast; it holds no token.
    expect(takeUnconfirmedNotice()).toBe(true);
    expect(takeUnconfirmedNotice()).toBe(false);
  });

  it("does not throw while offline and without an ID token", async () => {
    await signIn({ id: null });
    installFetch(() => {
      throw new TypeError("offline");
    });
    await expect(signOut()).resolves.toEqual({ revocationConfirmed: false, redirected: false });
    expect(getAccessToken()).toBeNull();
  });

  it("treats a hung request as failed after the timeout", async () => {
    vi.useFakeTimers();
    try {
      await signIn();
      vi.stubGlobal(
        "fetch",
        vi.fn(
          (_url: unknown, init?: RequestInit) =>
            new Promise((_resolve, reject) => {
              init?.signal?.addEventListener("abort", () =>
                reject(new DOMException("x", "AbortError")),
              );
            }),
        ),
      );
      const run = signOut();
      await vi.advanceTimersByTimeAsync(3_000 * 3 + 100);
      await expect(run).resolves.toMatchObject({ revocationConfirmed: false });
      expect(getAccessToken()).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it("counts 401 from the API as already revoked", async () => {
    await signIn();
    installFetch((call) =>
      adminRevoke(call) ? new Response(null, { status: 401 }) : new Response(null, { status: 503 }),
    );
    expect(await signOut()).toMatchObject({ revocationConfirmed: true });
  });

  it("is confirmed when only the provider answers", async () => {
    await signIn();
    installFetch((call) =>
      adminRevoke(call) ? new Response(null, { status: 422 }) : new Response(null, { status: 200 }),
    );
    expect(await signOut()).toMatchObject({ revocationConfirmed: true });
  });

  it("can skip the admin API call for an account that is not an administrator", async () => {
    await signIn();
    const network = installFetch();
    await signOut({ skipAdminRevoke: true });
    expect(network.calls.some(adminRevoke)).toBe(false);
    expect(network.calls.some(providerRevoke)).toBe(true);
  });
});

describe("idempotence", () => {
  it("shares one run between concurrent calls", async () => {
    await signIn();
    const network = installFetch();
    const [a, b] = await Promise.all([signOut(), signOut()]);
    expect(a).toBe(b);
    expect(network.calls.filter(adminRevoke)).toHaveLength(1);
    expect(assigned).toHaveLength(1);
  });

  it("is a quiet local clear when nobody is signed in", async () => {
    const network = installFetch();
    const result = await signOut();
    expect(network.calls).toHaveLength(0);
    expect(result).toEqual({ revocationConfirmed: true, redirected: false });
    await expect(signOut()).resolves.toBeDefined();
  });
});

describe("signed-out return from the authorization server", () => {
  it("recognises state=signed-out only without a code or error", () => {
    expect(isSignedOutCallback("?state=signed-out")).toBe(true);
    expect(isSignedOutCallback("?code=x&state=signed-out")).toBe(false);
    expect(isSignedOutCallback("?error=access_denied&state=signed-out")).toBe(false);
    expect(isSignedOutCallback("?state=abc")).toBe(false);
    expect(isSignedOutCallback("")).toBe(false);
  });
});

class FakeChannel {
  static instances: FakeChannel[] = [];
  posted: unknown[] = [];
  closed = false;
  private listeners = new Set<(event: MessageEvent) => void>();
  constructor(readonly name: string) {
    FakeChannel.instances.push(this);
  }
  postMessage(message: unknown) {
    this.posted.push(message);
  }
  addEventListener(_type: string, listener: (event: MessageEvent) => void) {
    this.listeners.add(listener);
  }
  removeEventListener(_type: string, listener: (event: MessageEvent) => void) {
    this.listeners.delete(listener);
  }
  close() {
    this.closed = true;
  }
  deliver(data: unknown) {
    for (const listener of this.listeners) listener({ data } as MessageEvent);
  }
}

describe("multi-tab sign-out", () => {
  beforeEach(() => {
    FakeChannel.instances = [];
    vi.stubGlobal("BroadcastChannel", FakeChannel);
  });

  it("announces the sign-out on the shared channel", async () => {
    await signIn();
    installFetch();
    await signOut();
    const posted = FakeChannel.instances
      .filter((c) => c.name === AUTH_CHANNEL)
      .flatMap((c) => c.posted);
    expect(posted).toEqual([{ type: "signed-out", from: expect.any(String) }]);
  });

  it("signs this tab out when another tab announces, without redirecting or calling the API", async () => {
    await signIn();
    const stop = listenForRemoteSignOut();
    const network = installFetch();
    const phase = renderHook(() => useAuthPhase());
    const channel = FakeChannel.instances.find((c) => c.name === AUTH_CHANNEL);
    expect(channel).toBeDefined();

    await act(async () => {
      channel?.deliver({ type: "signed-out", from: "some-other-tab" });
      await vi.waitFor(() => expect(getAccessToken()).toBeNull());
    });
    await vi.waitFor(() => expect(phase.result.current).toBe("signed-out"));

    expect(assigned).toHaveLength(0);
    expect(network.calls.some(adminRevoke)).toBe(false);
    // The tab's own tokens are still revoked at the provider.
    expect(network.calls.filter(providerRevoke).length).toBeGreaterThan(0);
    expect(window.sessionStorage.length).toBe(0);
    stop();
  });

  it("ignores its own message, unrelated messages, and a tab that is already signed out", async () => {
    const stop = listenForRemoteSignOut();
    const network = installFetch();
    const channel = FakeChannel.instances.find((c) => c.name === AUTH_CHANNEL);

    channel?.deliver({ type: "something-else", from: "other" });
    channel?.deliver({ type: "signed-out", from: "other" });
    channel?.deliver(null);
    await Promise.resolve();

    expect(network.calls).toHaveLength(0);
    stop();
  });
});

describe("secrets stay out of logs and URLs", () => {
  it("never writes a token to the console or to a request URL", async () => {
    const spies = (["log", "info", "warn", "error", "debug"] as const).map((level) =>
      vi.spyOn(console, level).mockImplementation(() => undefined),
    );
    await signIn();
    const network = installFetch();
    await signOut();

    for (const spy of spies) expect(spy).not.toHaveBeenCalled();
    for (const call of network.calls) {
      for (const secret of [ACCESS, REFRESH, ID]) expect(call.url).not.toContain(secret);
    }
    for (const nav of assigned) {
      expect(nav.url).not.toContain(ACCESS);
      expect(nav.url).not.toContain(REFRESH);
    }
  });
});
