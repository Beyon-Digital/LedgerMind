import fc from "fast-check";
import { afterEach, describe, expect, it, vi } from "vitest";
import { gql, type Client } from "urql";

import { createGraphQLClient, type GraphQLClientDeps } from "./client";
import {
  GET_ACCOUNT_BALANCES,
  GET_TRANSACTION_LEDGER,
  GET_PRIVATE_DOCUMENT_URL,
  BOOK_MANUAL_JOURNAL_ENTRY,
  OVERRIDE_AI_RECONCILIATION,
} from "./operations";
import type { DocumentNode } from "graphql";

/**
 * # Feature: web-application, Property 1: Every GraphQL operation carries the
 * active bearer and tenant
 *
 * Validates: Requirements 1.1, 1.2, 5.5
 *
 * For any `Auth_Session` token and `Active_Tenant_Context`, every operation
 * issued by the `GraphQL_Client` carries `Authorization: Bearer <token>` and,
 * when the operation accepts a `tenantId` argument, supplies exactly the active
 * tenant identifier as that argument's value.
 *
 * The client is exercised end-to-end through a stubbed global `fetch` that
 * captures each outbound request. urql v5 issues queries as `GET` (variables in
 * the URL query string) and mutations as `POST` (variables in the JSON body),
 * so both locations are inspected when reading back the request.
 */

/** A captured outbound request: its bearer header and decoded variables. */
interface CapturedRequest {
  authorization: string | null;
  variables: Record<string, unknown>;
}

/**
 * Read the GraphQL `variables` from a urql request, inspecting the JSON body
 * (mutations, `POST`) and the URL query string (queries, `GET`).
 */
function readVariables(url: string, init?: RequestInit): Record<string, unknown> {
  if (init?.body != null) {
    const body = JSON.parse(String(init.body)) as {
      variables?: Record<string, unknown>;
    };
    return body.variables ?? {};
  }
  const parsed = new URL(url, "http://localhost");
  const raw = parsed.searchParams.get("variables");
  return raw ? (JSON.parse(raw) as Record<string, unknown>) : {};
}

/**
 * Install a stubbed `globalThis.fetch` that records each request's bearer header
 * and variables, then resolves to a minimal JSON GraphQL response. The captured
 * array is shared so the predicate can assert against the in-flight request.
 */
function installFetch(captured: CapturedRequest[]): void {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      const headers = new Headers(init?.headers);
      captured.push({
        authorization: headers.get("authorization"),
        variables: readVariables(url, init),
      });
      return new Response(JSON.stringify({ data: {} }), {
        status: 200,
        headers: { "Content-Type": "application/json" },
      });
    }),
  );
}

function makeDeps(token: string, tenantId: string): GraphQLClientDeps {
  return {
    getToken: () => token,
    getTenantId: () => tenantId,
    getEpoch: () => 0,
    onAuthError: () => {},
    url: "/graphql",
  };
}

/** A non-tenant operation: declares no `$tenantId`, so none must be injected. */
const PING = gql`
  query Ping($id: ID!) {
    ping(id: $id)
  }
`;

interface OperationCase {
  /** Issue the operation against the client, returning the in-flight promise. */
  issue(client: Client): Promise<unknown>;
  /** Whether the operation declares a `$tenantId` argument (Req 1.2, 5.5). */
  acceptsTenant: boolean;
}

const operationCases: Record<string, OperationCase> = {
  accountBalances: {
    issue: (client) => client.query(GET_ACCOUNT_BALANCES, {}).toPromise(),
    acceptsTenant: true,
  },
  transactionLedger: {
    issue: (client) =>
      client.query(GET_TRANSACTION_LEDGER, { limit: 50, offset: 0 }).toPromise(),
    acceptsTenant: true,
  },
  privateDocumentUrl: {
    issue: (client) =>
      client
        .query(GET_PRIVATE_DOCUMENT_URL, { documentId: "doc-1" })
        .toPromise(),
    acceptsTenant: true,
  },
  bookJournalEntry: {
    issue: (client) =>
      client
        .mutation(BOOK_MANUAL_JOURNAL_ENTRY, {
          input: { description: "d", valueDate: "2025-01-01", lines: [] },
        })
        .toPromise(),
    acceptsTenant: true,
  },
  overrideReconciliation: {
    issue: (client) =>
      client
        .mutation(OVERRIDE_AI_RECONCILIATION, {
          bankTransactionId: "bt-1",
          matchedSystemEntityId: "se-1",
          overrideReason: "manual",
        })
        .toPromise(),
    acceptsTenant: true,
  },
  ping: {
    issue: (client) => client.query(PING as DocumentNode, { id: "x" }).toPromise(),
    acceptsTenant: false,
  },
};

/**
 * Tokens are header-safe values spanning the realistic JWT alphabet
 * (base64url segments joined by `.`). This keeps every generated value a legal
 * HTTP header value while still ranging over arbitrary token content.
 */
const tokenArb: fc.Arbitrary<string> = fc
  .array(
    fc.constantFrom(
      ..."ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_.".split(
        "",
      ),
    ),
    { minLength: 1, maxLength: 64 },
  )
  .map((cs) => cs.join(""));

/** Active tenant ids range over arbitrary non-empty Unicode strings. */
const tenantIdArb: fc.Arbitrary<string> = fc.string({
  unit: "grapheme",
  minLength: 1,
});

const operationKeyArb: fc.Arbitrary<string> = fc.constantFrom(
  ...Object.keys(operationCases),
);

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("# Feature: web-application, Property 1: Every GraphQL operation carries the active bearer and tenant", () => {
  it("attaches Bearer <token> and the active tenant id to every issued operation", async () => {
    await fc.assert(
      fc.asyncProperty(
        tokenArb,
        tenantIdArb,
        operationKeyArb,
        async (token, tenantId, opKey) => {
          const captured: CapturedRequest[] = [];
          installFetch(captured);

          const operation = operationCases[opKey]!;
          const client = createGraphQLClient(makeDeps(token, tenantId));

          await operation.issue(client);

          // Exactly one request reached the wire.
          expect(captured).toHaveLength(1);
          const request = captured[0]!;

          // Req 1.1 — every operation carries the active bearer token.
          expect(request.authorization).toBe(`Bearer ${token}`);

          if (operation.acceptsTenant) {
            // Req 1.2, 5.5 — a tenant-accepting operation carries exactly the
            // active tenant id as its `tenantId` argument.
            expect(request.variables.tenantId).toBe(tenantId);
          } else {
            // An operation that does not accept a tenant is left untouched.
            expect(request.variables.tenantId).toBeUndefined();
          }

          vi.unstubAllGlobals();
        },
      ),
      { numRuns: 100 },
    );
  });
});
