import { afterEach, describe, expect, it, vi } from "vitest";

import {
  createGraphQLClient,
  operationAcceptsTenant,
  type GraphQLClientDeps,
} from "./client";
import {
  GET_ACCOUNT_BALANCES,
  GET_TRANSACTION_LEDGER,
  getAccountBalances,
  getTransactionLedger,
} from "./operations";
import { gql } from "urql";

/**
 * Unit tests for the GraphQL_Client wiring (Requirements 1.1, 1.2, 1.3, 1.7,
 * 5.3, 5.5).
 *
 * The client is exercised end-to-end through a stubbed global `fetch`: each
 * request is captured so we can assert the attached bearer header (Req 1.1) and
 * the injected `tenantId` variable (Req 1.2, 5.5). The stub can advance the live
 * epoch mid-flight to verify a superseded response is dropped (Req 1.7, 5.3),
 * and can return a `401` to verify the auth side effect (Req 1.3). The
 * universal coverage lives in Properties 1 and 7 (tasks 4.3, 4.4).
 */

/** A captured outbound request: its headers and decoded GraphQL body. */
interface CapturedRequest {
  authorization: string | null;
  variables: Record<string, unknown>;
  query: unknown;
}

interface Harness {
  deps: GraphQLClientDeps;
  captured: CapturedRequest[];
  authErrors: number;
  setEpoch(epoch: number): void;
  setTenantId(tenantId: string): void;
  setToken(token: string | null): void;
}

/**
 * Read the GraphQL `query`/`variables` from a urql request. urql v5 issues
 * queries as `GET` (carrying `variables` in the URL query string) and mutations
 * as `POST` (carrying them in the JSON body), so both locations are inspected.
 */
function readRequest(url: string, init?: RequestInit): {
  variables: Record<string, unknown>;
  query: unknown;
} {
  if (init?.body != null) {
    const body = JSON.parse(String(init.body)) as {
      query?: unknown;
      variables?: Record<string, unknown>;
    };
    return { variables: body.variables ?? {}, query: body.query };
  }
  const parsed = new URL(url, "http://localhost");
  const rawVariables = parsed.searchParams.get("variables");
  return {
    variables: rawVariables ? (JSON.parse(rawVariables) as Record<string, unknown>) : {},
    query: parsed.searchParams.get("query"),
  };
}

/**
 * Install a stubbed `globalThis.fetch` that records each request and resolves to
 * a JSON GraphQL response. `onRequest` lets a test mutate live state (epoch)
 * at the moment the request is in flight. A non-200 `status` returns a
 * non-GraphQL body so urql surfaces it as a network-tier error carrying the
 * HTTP status (how a real `401`/`403` reaches the client).
 */
function installFetch(options: {
  responseData: unknown;
  status?: number;
  onRequest?: (harness: Harness) => void;
  harness: Harness;
}): void {
  const { responseData, status = 200, onRequest, harness } = options;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      const headers = new Headers(init?.headers);
      const { variables, query } = readRequest(url, init);
      harness.captured.push({
        authorization: headers.get("authorization"),
        variables,
        query,
      });
      onRequest?.(harness);
      const body =
        status >= 200 && status < 300
          ? JSON.stringify({ data: responseData })
          : JSON.stringify({ message: "error" });
      return new Response(body, {
        status,
        headers: { "Content-Type": "application/json" },
      });
    }),
  );
}

function makeHarness(initial: {
  token?: string | null;
  tenantId?: string;
  epoch?: number;
}): Harness {
  let token = "token" in initial ? (initial.token ?? null) : "tok-1";
  let tenantId = initial.tenantId ?? "tenant-a";
  let epoch = initial.epoch ?? 0;
  const captured: CapturedRequest[] = [];
  const harness: Harness = {
    captured,
    authErrors: 0,
    setEpoch: (next) => {
      epoch = next;
    },
    setTenantId: (next) => {
      tenantId = next;
    },
    setToken: (next) => {
      token = next;
    },
    deps: {
      getToken: () => token,
      getTenantId: () => tenantId,
      getEpoch: () => epoch,
      onAuthError: () => {
        harness.authErrors += 1;
      },
    },
  };
  return harness;
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("operationAcceptsTenant", () => {
  it("detects a $tenantId variable on tenant-scoped operations", () => {
    expect(operationAcceptsTenant(GET_ACCOUNT_BALANCES)).toBe(true);
    expect(operationAcceptsTenant(GET_TRANSACTION_LEDGER)).toBe(true);
  });

  it("returns false for an operation without a $tenantId variable", () => {
    const noTenant = gql`
      query Ping($id: ID!) {
        ping(id: $id)
      }
    `;
    expect(operationAcceptsTenant(noTenant)).toBe(false);
  });
});

describe("createGraphQLClient — bearer + tenant attachment", () => {
  it("attaches Authorization: Bearer <token> to every request (Req 1.1)", async () => {
    const harness = makeHarness({ token: "abc-123" });
    installFetch({
      responseData: { getAccountBalances: [] },
      harness,
    });

    const client = createGraphQLClient({ ...harness.deps, url: "/graphql" });
    await getAccountBalances(client);

    expect(harness.captured).toHaveLength(1);
    expect(harness.captured[0]?.authorization).toBe("Bearer abc-123");
  });

  it("injects the active tenant id as the tenantId variable (Req 1.2, 5.5)", async () => {
    const harness = makeHarness({ tenantId: "tenant-xyz" });
    installFetch({
      responseData: { getAccountBalances: [] },
      harness,
    });

    const client = createGraphQLClient({ ...harness.deps, url: "/graphql" });
    await getAccountBalances(client);

    expect(harness.captured[0]?.variables.tenantId).toBe("tenant-xyz");
  });

  it("preserves caller variables while injecting tenantId", async () => {
    const harness = makeHarness({ tenantId: "tenant-a" });
    installFetch({
      responseData: { getTransactionLedger: { totalCount: 0, entries: [] } },
      harness,
    });

    const client = createGraphQLClient({ ...harness.deps, url: "/graphql" });
    await getTransactionLedger(client, { limit: 50, offset: 100 });

    expect(harness.captured[0]?.variables).toMatchObject({
      tenantId: "tenant-a",
      limit: 50,
      offset: 100,
    });
  });

  it("omits the Authorization header when no token is held", async () => {
    const harness = makeHarness({ token: null });
    installFetch({
      responseData: { getAccountBalances: [] },
      harness,
    });

    const client = createGraphQLClient({ ...harness.deps, url: "/graphql" });
    await getAccountBalances(client);

    expect(harness.captured[0]?.authorization).toBeNull();
  });
});

describe("createGraphQLClient — epoch guard (Req 1.7, 5.3)", () => {
  it("delivers a response whose epoch still matches the live epoch", async () => {
    const harness = makeHarness({ epoch: 5 });
    installFetch({
      responseData: { getAccountBalances: [] },
      harness,
    });

    const client = createGraphQLClient({ ...harness.deps, url: "/graphql" });
    const result = await getAccountBalances(client);

    expect(result.ok).toBe(true);
  });

  it("drops a superseded response when the epoch advances mid-flight", async () => {
    const harness = makeHarness({ epoch: 0 });
    installFetch({
      responseData: { getAccountBalances: [] },
      harness,
      // Simulate a context switch / session change while the request is in
      // flight: the live epoch advances before the response is delivered.
      onRequest: (h) => h.setEpoch(1),
    });

    const client = createGraphQLClient({ ...harness.deps, url: "/graphql" });
    const result = await getAccountBalances(client);

    expect(result.ok).toBe(false);
  });
});

describe("createGraphQLClient — error classification (Req 1.3)", () => {
  it("invokes onAuthError on a 401-class response", async () => {
    const harness = makeHarness({});
    installFetch({
      responseData: {},
      status: 401,
      harness,
    });

    const client = createGraphQLClient({ ...harness.deps, url: "/graphql" });
    const result = await getAccountBalances(client);

    expect(result.ok).toBe(false);
    if (!result.ok) {
      expect(result.kind).toBe("authentication");
    }
    expect(harness.authErrors).toBe(1);
  });

  it("does not invoke onAuthError on a successful response", async () => {
    const harness = makeHarness({});
    installFetch({
      responseData: { getAccountBalances: [] },
      harness,
    });

    const client = createGraphQLClient({ ...harness.deps, url: "/graphql" });
    await getAccountBalances(client);

    expect(harness.authErrors).toBe(0);
  });
});
