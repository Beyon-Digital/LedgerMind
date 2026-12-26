import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  activeTenantId,
  activeWorkspace,
  clearWorkspace,
  hydrateWorkspace,
  resolveActiveWorkspace,
  selectWorkspace,
} from "./active-workspace";
import { accountingApi, ApiError } from "./accounting-api";
import {
  bindWorkspaceCache,
  createAppQueryClient,
  invalidateLedgerWrites,
  invalidateMediaWrites,
  invalidateTaxWrites,
  workspaceKeys,
} from "./query";

const TWO = {
  tenant_mappings: [
    { tenant_id: "tenant-a", label: "Alpha" },
    { tenant_id: "tenant-b", label: "Beta" },
  ],
};

function resolve(tenantId: string): void {
  resolveActiveWorkspace({ ...TWO, active_tenant_context: tenantId });
}

describe("workspace query keys", () => {
  beforeEach(() => {
    localStorage.clear();
    clearWorkspace();
  });
  afterEach(() => clearWorkspace());

  it("scopes every tenant key by tenant id — no cross-tenant key collision", () => {
    resolve("tenant-a");
    const a = workspaceKeys.overview();
    selectWorkspace("tenant-b");
    const b = workspaceKeys.overview();
    expect(a).not.toEqual(b);
    // Account detail + ledger live under the accounts prefix.
    expect(workspaceKeys.accountLedger("1000", "tenant-a")).toEqual([
      "lm",
      "tenant-a",
      "accounts",
      "1000",
      "ledger",
    ]);
  });

  it("never serves tenant-A cache entries under tenant-B keys", () => {
    const client = createAppQueryClient();
    resolve("tenant-a");
    client.setQueryData(workspaceKeys.accounts("tenant-a"), {
      accounts: [{ account_number: "SECRET-A" }],
    });
    expect(client.getQueryData(workspaceKeys.accounts("tenant-b"))).toBeUndefined();
  });

  it("wipes all tenant-scoped cache on workspace switch", async () => {
    const client = createAppQueryClient();
    const unbind = bindWorkspaceCache(client);
    resolve("tenant-a");
    client.setQueryData(workspaceKeys.accounts("tenant-a"), { accounts: ["a"] });
    client.setQueryData(workspaceKeys.media("tenant-a"), { pages: [] });
    client.setQueryData(workspaceKeys.copilotRun("run-1", "tenant-a"), { status: "queued" });
    expect(client.getQueryData(workspaceKeys.accounts("tenant-a"))).toBeDefined();

    selectWorkspace("tenant-b");
    // macrotask flush — cancelQueries is async.
    await new Promise((r) => setTimeout(r, 0));
    expect(client.getQueryData(workspaceKeys.accounts("tenant-a"))).toBeUndefined();
    expect(client.getQueryData(workspaceKeys.media("tenant-a"))).toBeUndefined();
    expect(client.getQueryData(workspaceKeys.copilotRun("run-1", "tenant-a"))).toBeUndefined();
    unbind();
  });

  it("membership is session-scoped — switch keeps it, sign-out clears it", async () => {
    expect(workspaceKeys.tenants()).toEqual(["session", "tenants"]);
    const client = createAppQueryClient();
    const unbind = bindWorkspaceCache(client);
    resolve("tenant-a");
    client.setQueryData(workspaceKeys.tenants(), { tenant_mappings: [] });
    client.setQueryData(workspaceKeys.accounts("tenant-a"), { accounts: ["a"] });

    // Workspace switch: tenant caches wiped, session membership survives —
    // the same login's tenant list doesn't change.
    selectWorkspace("tenant-b");
    await new Promise((r) => setTimeout(r, 0));
    expect(client.getQueryData(workspaceKeys.accounts("tenant-a"))).toBeUndefined();
    expect(client.getQueryData(workspaceKeys.tenants())).toBeDefined();

    // Sign-out: BOTH scopes cleared — membership can't leak into a new login.
    clearWorkspace();
    await new Promise((r) => setTimeout(r, 0));
    expect(client.getQueryData(workspaceKeys.tenants())).toBeUndefined();
    unbind();
  });

  it("a stale stored choice replaced during the tenants fetch lets that fetch land", async () => {
    const client = createAppQueryClient();
    const unbind = bindWorkspaceCache(client);
    localStorage.setItem("ledgermind.active_tenant_id", "gone");
    hydrateWorkspace();
    expect(activeTenantId()).toBe("gone");

    // The membership fetch finds the stored choice is no longer a member and
    // switches: tenant queries are cancelled, the list itself must arrive.
    const listed = await client.fetchQuery({
      queryKey: workspaceKeys.tenants(),
      queryFn: async () => {
        await new Promise((r) => setTimeout(r, 0));
        resolve("tenant-a");
        return TWO;
      },
    });
    expect(listed).toEqual(TWO);
    expect(activeTenantId()).toBe("tenant-a");
    expect(client.getQueryData(workspaceKeys.tenants())).toEqual(TWO);
    unbind();
  });

  it("first resolve does not cancel the tenants fetch that triggered it", async () => {
    const client = createAppQueryClient();
    const unbind = bindWorkspaceCache(client);
    let fetchAborted = false;
    const fetchMock = vi.fn().mockImplementation(
      (_url: unknown, init: RequestInit) =>
        new Promise<Response>((_resolve, reject) => {
          init.signal?.addEventListener("abort", () => {
            fetchAborted = true;
            reject(new DOMException("Aborted", "AbortError"));
          });
        }),
    );
    vi.stubGlobal("fetch", fetchMock);
    void client.prefetchQuery({
      queryKey: workspaceKeys.tenants(),
      queryFn: ({ signal }) =>
        // resolve happens inside the fetch — the first-ever resolve must
        // not cancel its own in-flight query.
        accountingApi.tenants({ signal }),
    });
    await new Promise((r) => setTimeout(r, 0));
    // simulate the payload arriving + resolving mid-flight
    resolve("tenant-a");
    await new Promise((r) => setTimeout(r, 0));
    expect(fetchAborted).toBe(false);
    unbind();
    vi.unstubAllGlobals();
  });

  it("live label follows the switch instantly — no stale workspace label", () => {
    resolve("tenant-a");
    expect(activeWorkspace()?.label).toBe("Alpha");
    selectWorkspace("tenant-b");
    // label resolves from the last-known membership immediately — not the
    // previous tenant's label and not a "Workspace" fallback.
    expect(activeWorkspace()?.tenant_id).toBe("tenant-b");
    expect(activeWorkspace()?.label).toBe("Beta");
    selectWorkspace("tenant-a");
    expect(activeWorkspace()?.label).toBe("Alpha");
  });

  it("wipes cache on sign-out (clearWorkspace)", async () => {
    const client = createAppQueryClient();
    const unbind = bindWorkspaceCache(client);
    resolve("tenant-a");
    client.setQueryData(workspaceKeys.overview("tenant-a"), { total_assets: "1.0000" });
    clearWorkspace();
    await new Promise((r) => setTimeout(r, 0));
    expect(client.getQueryData(workspaceKeys.overview("tenant-a"))).toBeUndefined();
    expect(activeTenantId()).toBeNull();
    unbind();
  });
});

describe("targeted invalidation", () => {
  beforeEach(() => {
    localStorage.clear();
    clearWorkspace();
    resolve("tenant-a");
  });
  afterEach(() => clearWorkspace());

  it("a journal post dirties ledger domains but never media or tax packs", async () => {
    const client = createAppQueryClient();
    const untouched = [
      workspaceKeys.media("tenant-a"),
      workspaceKeys.taxPacks("tenant-a"),
      workspaceKeys.automations("tenant-a"),
    ];
    const affected = [
      workspaceKeys.overview("tenant-a"),
      workspaceKeys.accounts("tenant-a"),
      workspaceKeys.account("1000", "tenant-a"),
      workspaceKeys.accountLedger("1000", "tenant-a"),
      workspaceKeys.ledger("tenant-a"),
      workspaceKeys.trialBalance("tenant-a"),
    ];
    for (const key of [...untouched, ...affected]) client.setQueryData(key, { seeded: true });
    await invalidateLedgerWrites(client, "tenant-a");
    const dirty = (key: readonly unknown[]) =>
      client.getQueryCache().find({ queryKey: key })?.state.isInvalidated ?? false;
    for (const key of affected) expect(dirty(key)).toBe(true);
    for (const key of untouched) expect(dirty(key)).toBe(false);
  });

  it("a tax write dirties tax/reports AND the accounts it can create", async () => {
    const client = createAppQueryClient();
    const dirty = (key: readonly unknown[]) =>
      client.getQueryCache().find({ queryKey: key })?.state.isInvalidated ?? false;
    const shouldDirty = [
      workspaceKeys.tax("tenant-a"),
      workspaceKeys.trialBalance("tenant-a"),
      // ensure_role_accounts creates chart accounts on enable/upgrade.
      workspaceKeys.accounts("tenant-a"),
      workspaceKeys.account("2200", "tenant-a"),
      workspaceKeys.overview("tenant-a"),
    ];
    const untouched = [workspaceKeys.media("tenant-a"), workspaceKeys.ledger("tenant-a")];
    for (const key of [...shouldDirty, ...untouched]) client.setQueryData(key, { seeded: true });
    await invalidateTaxWrites(client, "tenant-a");
    for (const key of shouldDirty) expect(dirty(key)).toBe(true);
    for (const key of untouched) expect(dirty(key)).toBe(false);
  });

  it("a media upload dirties only the media prefix (list + stats)", async () => {
    const client = createAppQueryClient();
    client.setQueryData(workspaceKeys.accounts("tenant-a"), { seeded: true });
    client.setQueryData(workspaceKeys.mediaStats("tenant-a"), { seeded: true });
    await invalidateMediaWrites(client, "tenant-a");
    const dirty = (key: readonly unknown[]) =>
      client.getQueryCache().find({ queryKey: key })?.state.isInvalidated ?? false;
    expect(dirty(workspaceKeys.mediaStats("tenant-a"))).toBe(true);
    // accounts are not media — untouched.
    expect(dirty(workspaceKeys.accounts("tenant-a"))).toBe(false);
  });
});

describe("request cancellation + error semantics", () => {
  beforeEach(() => {
    localStorage.clear();
    clearWorkspace();
    resolve("tenant-a");
  });
  afterEach(() => {
    clearWorkspace();
    vi.unstubAllGlobals();
  });

  it("forwards the query-manager signal into fetch", async () => {
    const fetchMock = vi.fn().mockImplementation(() =>
      Promise.resolve(
        new Response(JSON.stringify({ accounts: [] }), {
          status: 200,
          headers: { "content-type": "application/json" },
        }),
      ),
    );
    vi.stubGlobal("fetch", fetchMock);
    const controller = new AbortController();
    await accountingApi.tenants({ signal: controller.signal });
    expect(fetchMock).toHaveBeenCalledOnce();
    const passedSignal = (fetchMock.mock.calls[0]?.[1] as RequestInit).signal as AbortSignal;
    controller.abort();
    expect(passedSignal.aborted).toBe(true);
  });

  it("an abort during the switch prevents an A-response from resolving into a query", async () => {
    // fetch that hangs until its signal aborts — the response "resolving
    // during the switch" can never land, so nothing commits to the cache.
    const fetchMock = vi.fn().mockImplementation(
      (_url: unknown, init: RequestInit) =>
        new Promise<Response>((_resolve, reject) => {
          init.signal?.addEventListener("abort", () =>
            reject(new DOMException("Aborted", "AbortError")),
          );
        }),
    );
    vi.stubGlobal("fetch", fetchMock);
    const client = createAppQueryClient();
    const unbind = bindWorkspaceCache(client);
    const key = workspaceKeys.accounts("tenant-a");
    void client.prefetchQuery({
      queryKey: key,
      queryFn: ({ signal }) => accountingApi.tenants({ signal }),
    });
    selectWorkspace("tenant-b");
    await new Promise((r) => setTimeout(r, 10));
    // The aborted fetch neither errored the query nor committed A's data.
    expect(client.getQueryData(workspaceKeys.accounts("tenant-b"))).toBeUndefined();
    expect(client.getQueryData(key)).toBeUndefined();
    unbind();
  });

  it("maps statuses to structured ApiError kinds", async () => {
    const cases: Array<[number, string]> = [
      [400, "validation"],
      [401, "unauthenticated"],
      [403, "forbidden"],
      [404, "not_found"],
      [409, "conflict"],
      [429, "throttled"],
      [503, "server"],
    ];
    for (const [status, kind] of cases) {
      vi.stubGlobal(
        "fetch",
        vi
          .fn()
          .mockResolvedValue(
            new Response(JSON.stringify({ error: { message: `err ${status}` } }), { status }),
          ),
      );
      const err = await accountingApi.tenants().catch((e: unknown) => e);
      expect(err).toBeInstanceOf(ApiError);
      expect((err as ApiError).kind).toBe(kind);
      expect((err as ApiError).status).toBe(status);
    }
  });

  it("a transport failure surfaces as ApiError 'network', not a raw reject", async () => {
    vi.stubGlobal("fetch", vi.fn().mockRejectedValue(new TypeError("Failed to fetch")));
    const err = await accountingApi.tenants().catch((e: unknown) => e);
    expect(err).toBeInstanceOf(ApiError);
    expect((err as ApiError).kind).toBe("network");
    expect((err as ApiError).status).toBe(0);
  });

  it("aborts still propagate as rejections, not ApiError 'network'", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn().mockRejectedValue(new DOMException("The user aborted a request.", "AbortError")),
    );
    const err = await accountingApi.tenants().catch((e: unknown) => e);
    expect(err).not.toBeInstanceOf(ApiError);
    expect((err as DOMException).name).toBe("AbortError");
  });
});

describe("mutation success feedback (ADR-0013)", () => {
  it("raises a toast only for a mutation that names its success message", async () => {
    const { toast, Toaster } = await import("@finops/ui/primitives");
    const { render, screen, act } = await import("@testing-library/react");
    const client = createAppQueryClient();
    const { createElement } = await import("react");
    render(createElement(Toaster));
    await act(async () => {
      toast.clear();
      await client
        .getMutationCache()
        .build(client, { mutationFn: async () => 1, meta: { success: "Item saved" } })
        .execute(undefined);
      await client
        .getMutationCache()
        .build(client, { mutationFn: async () => 1 })
        .execute(undefined);
    });
    expect(screen.queryAllByText("Item saved").length).toBeGreaterThan(0);
    expect(screen.queryAllByRole("status").length).toBeGreaterThan(0);
    toast.clear();
  });
});
