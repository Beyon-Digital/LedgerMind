import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import "./accounting-api"; // side-effect: wires configureClientEnvironment for requestJson
import {
  ApiError,
  commandIdempotencyKey,
  sumMoney,
  scaledMoney,
  formatScaled,
  unwrapV2Read,
} from "@finops/api-client";

import { resolveActiveWorkspace, clearWorkspace, selectWorkspace } from "./active-workspace";
import {
  createAppQueryClient,
  bindWorkspaceCache,
  invalidateLedgerWrites,
  workspaceKeys,
} from "./query";
import {
  activePrimaryBookId,
  findAccountByNumber,
  getBookAccount,
  listAccountLines,
  listAutomations,
  listBookAccounts,
  postJournalEntry,
} from "./finance";

/**
 * HC07 — the assertions the retired Next.js/urql suites were proving, ported
 * onto the ACTIVE stack's v2 finance surface (`src/lib/finance.ts` over
 * `@finops/api-client`). Sources:
 *
 *  - `lib/money/decimal.test.ts` + `decimal.property.test.ts` → the shared
 *    `scaledMoney`/`formatScaled`/`sumMoney` helpers (exact decimal, no float
 *    coercion, always-4dp rendering).
 *  - `lib/ledger/paging.property.test.ts` → the v2 keyset reads: cursor
 *    forwarding, termination on `next_cursor: null` / `has_more: false`,
 *    bounded page folding, ordered-scan early exit.
 *  - `lib/auth/tenant-context*.test.tsx` → book-scoped `workspaceKeys` and
 *    write-invalidation coverage (tenant/book cache isolation).
 *  - `components/journal-entry-form*.test.tsx` → the `journal.post` wire
 *    contract: `{idempotency_key, payload}` body shape and a key that is
 *    stable for the same logical operation across every retry.
 *  - `lib/graphql/client.test.ts` error-mapping asserts → the v2 structured
 *    envelope `{error:{code,reason,next_action}}` reaching `ApiError`.
 *  - New for the cutover (no legacy equivalent): `commandWithRecovery`'s
 *    same-key retry then `GET /outcomes/{op}/{key}` recovery.
 */

const TENANTS = {
  tenant_mappings: [
    { tenant_id: "tenant-a", label: "Alpha" },
    { tenant_id: "tenant-b", label: "Beta" },
  ],
};

function resolve(tenantId = "tenant-a"): void {
  resolveActiveWorkspace({ ...TENANTS, active_tenant_context: tenantId });
}

function jsonResponse(status: number, body: unknown): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

/** The real wire shape: every `/reads/*` handler wraps via
 * `wrap_read` → `{ok:true,data:…}` (wire.rs). Commands/outcomes return
 * their payload at the top level instead. */
const readResponse = (data: unknown) => jsonResponse(200, { ok: true, data });
const executionResponse = () =>
  jsonResponse(200, {
    ok: true,
    operation: "journal.post",
    replayed: false,
    state: "committed",
    receipt: RECEIPT,
    effects: [],
  });

function stubFetch(handler: (url: string, init: RequestInit) => Response | Promise<Response>) {
  const fetchMock = vi
    .fn()
    .mockImplementation((url: string, init: RequestInit) => Promise.resolve(handler(url, init)));
  vi.stubGlobal("fetch", fetchMock);
  return fetchMock;
}

const ACCOUNT = (n: string, id = `id-${n}`): object => ({
  id,
  account_number: n,
  account_name: `Account ${n}`,
  account_type: "asset",
  is_active: true,
  balance: "1200.0000",
});

const RECEIPT = {
  command_id: "cmd-1",
  operation: "journal.post",
  contract_version: 1,
  idempotency_key: "k",
  payload_digest: "d",
  principal_kind: "user",
  principal_id: "u-1",
  membership_id: null,
  entity_id: "e-1",
  book_id: "b-1",
  claim_id: null,
  channel: "rest",
  state: "committed",
  result: null,
  error_code: null,
};

beforeEach(() => {
  localStorage.clear();
  clearWorkspace();
  resolve("tenant-a");
});
afterEach(() => {
  vi.unstubAllGlobals();
  clearWorkspace();
});

describe("exact money (ported from lib/money/decimal)", () => {
  it("sums decimals with no float drift — the 0.1 + 0.2 trap", () => {
    expect(sumMoney(["0.1", "0.2"])).toBe("0.3000");
    expect(sumMoney(["1200.0000", "-3450.75", "10"])).toBe("-2,240.7500");
  });

  it("never coerces junk to money — non-decimal input contributes 0", () => {
    expect(scaledMoney("abc")).toBe(0n);
    expect(scaledMoney("1.2.3")).toBe(0n);
    expect(scaledMoney("")).toBe(0n);
    expect(scaledMoney("12,00")).toBe(0n);
  });

  it("renders grouped with exactly 4 fractional digits", () => {
    expect(formatScaled(123456789n)).toBe("12,345.6789");
    expect(formatScaled(-5000n)).toBe("-0.5000");
    expect(sumMoney(["9999999999999999999999.9999", "0.0001"])).toBe(
      "10,000,000,000,000,000,000,000.0000",
    );
  });
});

describe("v2 read envelope (live-verified wire shape)", () => {
  it("unwraps {ok:true,data} — the wrap_read contract every /reads/* handler uses", () => {
    expect(unwrapV2Read({ ok: true, data: { items: [1, 2] } })).toEqual({ items: [1, 2] });
    expect(unwrapV2Read<{ id: string }>({ ok: true, data: { id: "b-1" } }).id).toBe("b-1");
    // Tolerant of bare payloads — an unwrapped future read cannot break us.
    expect(unwrapV2Read({ items: [] })).toEqual({ items: [] });
    expect(unwrapV2Read(null)).toBeNull();
  });

  it("active_primary_book returns data as a BARE uuid string — not a row object", async () => {
    // Live-verified: the handler serializes Option<Uuid> → data:"<uuid>".
    stubFetch(() => readResponse("b-uuid-1"));
    await expect(activePrimaryBookId()).resolves.toBe("b-uuid-1");
  });

  it("active_primary_book null → null (unprovisioned entity), {id} tolerated", async () => {
    stubFetch(() => readResponse(null));
    await expect(activePrimaryBookId()).resolves.toBeNull();
    stubFetch(() => readResponse({ id: "b-2" }));
    await expect(activePrimaryBookId()).resolves.toBe("b-2");
  });
});

describe("book-scoped reads (ported from lib/ledger/paging + lib/graphql queries)", () => {
  it("listBookAccounts folds keyset pages: cursor forwarded verbatim, stops at next_cursor null", async () => {
    const fetchMock = stubFetch((url) => {
      if (url.includes("cursor=c2")) {
        return readResponse({ items: [ACCOUNT("3000")], next_cursor: null });
      }
      return readResponse({ items: [ACCOUNT("1000")], next_cursor: "c2" });
    });
    const accounts = await listBookAccounts("book-1");
    expect(accounts.map((a) => a.account_number)).toEqual(["1000", "3000"]);
    expect(fetchMock).toHaveBeenCalledTimes(2);
    const firstUrl = String(fetchMock.mock.calls[0]?.[0]);
    const secondUrl = String(fetchMock.mock.calls[1]?.[0]);
    expect(firstUrl).toContain("/api/v2/finance/reads/core/accounts");
    expect(firstUrl).toContain("book_id=book-1");
    expect(firstUrl).not.toContain("cursor=");
    expect(secondUrl).toContain("cursor=c2");
    // Tenant scoping rides the header on every call.
    const headers = new Headers(fetchMock.mock.calls[0]?.[1]?.headers);
    expect(headers.get("x-tenant-id")).toBe("tenant-a");
  });

  it("bounded: a server that never ends the cursor does not loop forever", async () => {
    const fetchMock = stubFetch(() =>
      readResponse({ items: [ACCOUNT("1000")], next_cursor: "again" }),
    );
    await listBookAccounts("book-1");
    expect(fetchMock.mock.calls.length).toBe(40); // MAX_ACCOUNT_PAGES
  });

  it("findAccountByNumber early-exits once the ordered list passes the target", async () => {
    const fetchMock = stubFetch(() =>
      readResponse({ items: [ACCOUNT("5000")], next_cursor: "more" }),
    );
    const hit = await findAccountByNumber("book-1", "4000");
    expect(hit).toBeNull();
    expect(fetchMock).toHaveBeenCalledTimes(1); // ordered scan stops, no cursor follow
  });

  it("findAccountByNumber follows the cursor while rows still precede the target", async () => {
    const fetchMock = stubFetch((url) =>
      url.includes("cursor=c2")
        ? readResponse({ items: [ACCOUNT("4000")], next_cursor: null })
        : readResponse({ items: [ACCOUNT("1000")], next_cursor: "c2" }),
    );
    const hit = await findAccountByNumber("book-1", "4000");
    expect(hit?.account_number).toBe("4000");
    expect(fetchMock).toHaveBeenCalledTimes(2);
  });

  it("getBookAccount uses the server's `?id=` contract, scoped by book_id", async () => {
    const fetchMock = stubFetch(() => readResponse(ACCOUNT("1000", "acct-uuid")));
    const row = await getBookAccount("book-1", "acct-uuid");
    expect(row?.id).toBe("acct-uuid");
    const url = String(fetchMock.mock.calls[0]?.[0]);
    expect(url).toContain("/api/v2/finance/reads/core/account");
    expect(url).toContain("id=acct-uuid");
    expect(url).toContain("book_id=book-1");
    expect(url).not.toContain("account_id=");
  });

  it("listAccountLines passes the spec as ?spec=JSON and maps the page block", async () => {
    const fetchMock = stubFetch(() =>
      readResponse({
        rows: [
          {
            line_id: "l1",
            journal_id: "j1",
            ordinal: 1,
            account_id: "a1",
            account_number: "1000",
            accounting_date: "2026-01-05",
            head_seq: 7,
            debit: "25.0000",
            credit: "0.0000",
            currency: "USD",
            journal_date: "2026-01-05",
            journal_description: "Opening",
            command_id: "cmd-9",
            reversal_of: null,
            posted_at: "2026-01-05T00:00:00+00:00",
          },
        ],
        page: { next_cursor: "lcur2", has_more: true },
      }),
    );
    const page = await listAccountLines("book-1", "a1", "lcur1", 25);
    expect(page.rows).toHaveLength(1);
    expect(page.page).toEqual({ next_cursor: "lcur2", has_more: true });
    const url = String(fetchMock.mock.calls[0]?.[0]);
    expect(url).toContain("/api/v2/finance/reads/temporal/journal_lines");
    const spec = JSON.parse(decodeURIComponent(url.split("spec=")[1]!));
    expect(spec).toMatchObject({
      book_id: "book-1",
      account_id: "a1",
      cursor: "lcur1",
      limit: 25,
    });
  });

  it("listAutomations reads copilot/list_automation items", async () => {
    stubFetch(() =>
      readResponse({
        items: [
          {
            automation_id: "auto-1",
            name: "Nightly recon",
            profile_id: null,
            schedule_kind: "daily",
            approval_mode: "auto",
            state: "active",
            runs_count: 12,
            next_due_at: "2026-10-06T00:00:00+00:00",
          },
        ],
      }),
    );
    const rows = await listAutomations();
    expect(rows).toHaveLength(1);
    expect(rows[0]?.automation_id).toBe("auto-1");
  });
});

describe("journal.post (ported from journal-entry-form suite — wire contract)", () => {
  const input = {
    description: "Opening entry",
    accounting_date: "2026-01-05",
    lines: [
      { account_number: "1000", debit: "25.0000", credit: "0.0000" },
      { account_number: "4000", debit: "0.0000", credit: "25.0000" },
    ],
  };

  it("posts {idempotency_key, payload} to /commands/journal.post", async () => {
    const fetchMock = stubFetch(() => executionResponse());
    const result = await postJournalEntry("tenant-a", "book-1", input);
    expect(result.receipt.command_id).toBe("cmd-1");
    const url = String(fetchMock.mock.calls[0]?.[0]);
    expect(url).toBe("http://localhost:8101/api/v2/finance/commands/journal.post");
    const body = JSON.parse(String(fetchMock.mock.calls[0]?.[1]?.body)) as {
      idempotency_key: string;
      payload: Record<string, unknown>;
    };
    expect(body.idempotency_key).toMatch(/^journal\.post:tenant-a-[0-9a-f]{64}$/);
    expect(body.payload).toEqual({
      book_id: "book-1",
      accounting_date: "2026-01-05",
      description: "Opening entry",
      lines: input.lines,
    });
  });

  it("sends x-book-id — the command claim binds the book via the header", async () => {
    const fetchMock = stubFetch(() => executionResponse());
    await postJournalEntry("tenant-a", "book-1", input);
    const headers = new Headers(fetchMock.mock.calls[0]?.[1]?.headers);
    expect(headers.get("x-book-id")).toBe("book-1");
    expect(headers.get("x-tenant-id")).toBe("tenant-a");
  });

  it("the same logical op derives the same key — retries never mint a fresh one", async () => {
    const fetchMock = stubFetch(() => executionResponse());
    await postJournalEntry("tenant-a", "book-1", input);
    await postJournalEntry("tenant-a", "book-1", input);
    const key = (c: number) =>
      (JSON.parse(String(fetchMock.mock.calls[c]?.[1]?.body)) as { idempotency_key: string })
        .idempotency_key;
    expect(key(0)).toBe(key(1));
  });

  it("changed content or a different tenant derives a different key", () => {
    const scope = "journal.post:tenant-a";
    const base = commandIdempotencyKey(scope, input);
    expect(commandIdempotencyKey(scope, input)).toBe(base);
    expect(commandIdempotencyKey(scope, { ...input, description: "other" })).not.toBe(base);
    expect(commandIdempotencyKey("journal.post:tenant-b", input)).not.toBe(base);
    // Canonicalized: object key order must not change the derived key.
    const reordered = {
      lines: input.lines,
      description: input.description,
      accounting_date: input.accounting_date,
    };
    expect(commandIdempotencyKey(scope, reordered)).toBe(base);
  });

  it("a 5xx retries the SAME key once, then resolves the recorded outcome", async () => {
    const fetchMock = stubFetch((url) => {
      if (url.includes("/outcomes/")) {
        return jsonResponse(200, {
          found: true,
          status: "committed",
          receipt: RECEIPT,
          effects: [],
        });
      }
      return jsonResponse(500, {
        error: { code: "unavailable", reason: "down", next_action: "retry" },
      });
    });
    const result = await postJournalEntry("tenant-a", "book-1", input);
    expect((result as { recovered?: boolean }).recovered).toBe(true);
    expect(fetchMock).toHaveBeenCalledTimes(3);
    const bodies = [0, 1].map(
      (i) =>
        (JSON.parse(String(fetchMock.mock.calls[i]?.[1]?.body)) as { idempotency_key: string })
          .idempotency_key,
    );
    expect(bodies[0]).toBe(bodies[1]);
    expect(String(fetchMock.mock.calls[2]?.[0])).toContain(
      `/api/v2/finance/outcomes/journal.post/${encodeURIComponent(bodies[0]!)}`,
    );
  });

  it("a 4xx is NOT retried — the structured error surfaces immediately", async () => {
    const fetchMock = stubFetch(() =>
      jsonResponse(422, {
        error: {
          code: "unbalanced_lines",
          reason: "debits do not equal credits",
          next_action: "fix_lines",
        },
      }),
    );
    const err = await postJournalEntry("tenant-a", "book-1", input).catch((e: unknown) => e);
    expect(err).toBeInstanceOf(ApiError);
    expect((err as ApiError).status).toBe(422);
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });
});

describe("structured errors (ported status→kind map + v2 envelope)", () => {
  it("maps {error:{code,reason,next_action}} into ApiError.code/nextAction + detail", async () => {
    stubFetch(() =>
      jsonResponse(409, {
        error: {
          code: "book_closed",
          reason: "The book is closed for posting",
          next_action: "reopen_book",
        },
      }),
    );
    const err = await listBookAccounts("book-1").catch((e: unknown) => e);
    expect(err).toBeInstanceOf(ApiError);
    expect((err as ApiError).kind).toBe("conflict");
    expect((err as ApiError).code).toBe("book_closed");
    expect((err as ApiError).nextAction).toBe("reopen_book");
    expect((err as ApiError).message).toContain("book is closed");
  });

  it("legacy {error:{message}} bodies still map detail only", async () => {
    stubFetch(() => jsonResponse(403, { error: { message: "scope denied" } }));
    const err = await listBookAccounts("book-1").catch((e: unknown) => e);
    expect((err as ApiError).kind).toBe("forbidden");
    expect((err as ApiError).code).toBeUndefined();
    expect((err as ApiError).message).toContain("scope denied");
  });
});

describe("book-scoped cache keys (ported from tenant-context isolation suite)", () => {
  it("accounts keys differ across books within one tenant", () => {
    resolve("tenant-a");
    const b1 = workspaceKeys.accounts("tenant-a", "book-1");
    const b2 = workspaceKeys.accounts("tenant-a", "book-2");
    expect(b1).not.toEqual(b2);
    expect(b1).toEqual(["lm", "tenant-a", "books", "book-1", "accounts"]);
    // Unbooked legacy callers keep the old shape.
    expect(workspaceKeys.accounts("tenant-a")).toEqual(["lm", "tenant-a", "accounts"]);
    expect(workspaceKeys.accountLedger("1000", "tenant-a", "book-1")).toEqual([
      "lm",
      "tenant-a",
      "books",
      "book-1",
      "accounts",
      "1000",
      "ledger",
    ]);
  });

  it("invalidateLedgerWrites covers book-scoped reads for the tenant", async () => {
    const client = createAppQueryClient();
    resolve("tenant-a");
    const bookAccountsKey = workspaceKeys.accounts("tenant-a", "book-1");
    const bookKey = workspaceKeys.financeBook("tenant-a");
    client.setQueryData(bookAccountsKey, [{ n: "1000" }]);
    client.setQueryData(bookKey, "book-1");
    await invalidateLedgerWrites(client, "tenant-a");
    // Every read under the book prefix is invalidated by a ledger write...
    expect(client.getQueryState(bookAccountsKey)?.isInvalidated).toBe(true);
    // ...but NOT the book identity itself — a journal write cannot change
    // which book is primary, so a needless refetch storm is avoided.
    expect(client.getQueryState(bookKey)?.isInvalidated).not.toBe(true);
  });

  it("a workspace switch cannot serve tenant-A's book cache to tenant-B", async () => {
    const client = createAppQueryClient();
    const unbind = bindWorkspaceCache(client);
    resolve("tenant-a");
    client.setQueryData(workspaceKeys.accounts("tenant-a", "book-1"), [{ secret: "A" }]);
    client.setQueryData(workspaceKeys.financeBook("tenant-a"), "book-1");
    selectWorkspace("tenant-b");
    await new Promise((r) => setTimeout(r, 0));
    expect(client.getQueryData(workspaceKeys.accounts("tenant-a", "book-1"))).toBeUndefined();
    expect(client.getQueryData(workspaceKeys.accounts("tenant-b", "book-1"))).toBeUndefined();
    unbind();
  });
});
