import { CombinedError, type Client } from "urql";
import { describe, expect, it, vi } from "vitest";

import {
  bookManualJournalEntry,
  classifyError,
  getAccountBalances,
  getPrivateDocumentUrl,
  getTransactionLedger,
  overrideAiReconciliation,
} from "./operations";
import {
  decodeMonetary,
  type JournalEntryInput,
  type MonetaryString,
} from "./types";

/**
 * Unit tests for the typed GraphQL operation surface and the money codec
 * (Requirements 1.5, 1.6).
 *
 * They assert that (a) monetary fields survive deserialization verbatim as
 * exact strings with no `Number()`/`parseFloat()` coercion, (b) each operation
 * issues the expected document and variables and maps the response through the
 * codec, and (c) `401`/`403` results classify as authentication/authorization
 * errors. The universal money round-trip / no-coercion coverage lives in the
 * Decimal_Engine Property 2 test.
 */

const m = (s: string): MonetaryString => s as MonetaryString;

/**
 * Build a fake urql `Client` whose `query`/`mutation` capture the document +
 * variables they were called with and resolve to a fixed `OperationResult`.
 */
function fakeClient(outcome: { data?: unknown; error?: CombinedError }): {
  client: Client;
  queries: Array<{ query: unknown; variables: unknown }>;
  mutations: Array<{ query: unknown; variables: unknown }>;
} {
  const queries: Array<{ query: unknown; variables: unknown }> = [];
  const mutations: Array<{ query: unknown; variables: unknown }> = [];
  const client = {
    query: (query: unknown, variables: unknown) => {
      queries.push({ query, variables });
      return { toPromise: async () => outcome };
    },
    mutation: (query: unknown, variables: unknown) => {
      mutations.push({ query, variables });
      return { toPromise: async () => outcome };
    },
  } as unknown as Client;
  return { client, queries, mutations };
}

describe("decodeMonetary", () => {
  it("retains an exact decimal string verbatim without any number coercion", () => {
    // A value that would lose precision if passed through Number()/parseFloat.
    const exact = "9999999999999999999999.9999";
    const decoded = decodeMonetary(exact);
    expect(decoded).toBe(exact);
    // Confirm the codec did not silently route through a float.
    expect(decoded).not.toBe(String(Number(exact)));
  });

  it("does not call Number or parseFloat while decoding", () => {
    const numberSpy = vi.spyOn(globalThis, "Number" as never);
    const parseFloatSpy = vi.spyOn(globalThis, "parseFloat" as never);
    decodeMonetary("1200.0000");
    expect(numberSpy).not.toHaveBeenCalled();
    expect(parseFloatSpy).not.toHaveBeenCalled();
    numberSpy.mockRestore();
    parseFloatSpy.mockRestore();
  });

  it("yields a non-decimal marker for a non-string value rather than coercing", () => {
    expect(decodeMonetary(1234.5 as unknown)).toBe("");
    expect(decodeMonetary(null)).toBe("");
    expect(decodeMonetary(undefined)).toBe("");
  });
});

describe("getAccountBalances", () => {
  it("maps balances and keeps each balance as an exact string", async () => {
    const { client, queries } = fakeClient({
      data: {
        getAccountBalances: [
          {
            accountId: "a1",
            accountNumber: "1000",
            accountName: "Cash",
            balance: "1200.0000",
          },
        ],
      },
    });

    const result = await getAccountBalances(client);

    expect(result.ok).toBe(true);
    if (result.ok) {
      expect(result.data).toHaveLength(1);
      expect(result.data[0]?.balance).toBe("1200.0000");
      expect(typeof result.data[0]?.balance).toBe("string");
    }
    expect(queries).toHaveLength(1);
  });

  it("returns an empty list when the field is absent", async () => {
    const { client } = fakeClient({ data: {} });
    const result = await getAccountBalances(client);
    expect(result.ok && result.data).toEqual([]);
  });
});

describe("getTransactionLedger", () => {
  it("passes limit/offset and decodes debits/credits as exact strings", async () => {
    const { client, queries } = fakeClient({
      data: {
        getTransactionLedger: {
          totalCount: 2,
          entries: [
            {
              id: "e1",
              postedAt: "2026-01-01T00:00:00Z",
              description: "Sale",
              debits: "500.0000",
              credits: "0.0000",
            },
          ],
        },
      },
    });

    const result = await getTransactionLedger(client, { limit: 50, offset: 100 });

    expect(queries[0]?.variables).toMatchObject({ limit: 50, offset: 100 });
    expect(result.ok).toBe(true);
    if (result.ok) {
      expect(result.data.totalCount).toBe(2);
      expect(result.data.entries[0]?.debits).toBe("500.0000");
      expect(result.data.entries[0]?.credits).toBe("0.0000");
    }
  });
});

describe("getPrivateDocumentUrl", () => {
  it("passes the documentId and returns the SAS result", async () => {
    const { client, queries } = fakeClient({
      data: {
        getPrivateDocumentUrl: {
          documentId: "doc-1",
          authorizedUrl: "https://blob.example/doc-1?sig=abc",
          expiresAt: "2026-01-01T01:00:00Z",
        },
      },
    });

    const result = await getPrivateDocumentUrl(client, { documentId: "doc-1" });

    expect(queries[0]?.variables).toMatchObject({ documentId: "doc-1" });
    expect(result.ok && result.data.authorizedUrl).toContain("doc-1");
  });
});

describe("bookManualJournalEntry", () => {
  it("transmits each amount as its exact string and returns the status", async () => {
    const input: JournalEntryInput = {
      description: "Manual entry",
      valueDate: "2026-01-01",
      lines: [
        { accountNumber: "1000", debitAmount: m("100.0000"), creditAmount: m("0.0000") },
        { accountNumber: "4000", debitAmount: m("0.0000"), creditAmount: m("100.0000") },
      ],
    };
    const { client, mutations } = fakeClient({
      data: {
        bookManualJournalEntry: {
          success: true,
          aggregateVersion: 7,
          errorDetails: null,
        },
      },
    });

    const result = await bookManualJournalEntry(client, { input });

    const sent = mutations[0]?.variables as { input: JournalEntryInput };
    expect(sent.input.lines[0]?.debitAmount).toBe("100.0000");
    expect(typeof sent.input.lines[0]?.debitAmount).toBe("string");
    expect(result.ok).toBe(true);
    if (result.ok) {
      expect(result.data.success).toBe(true);
      expect(result.data.aggregateVersion).toBe(7);
      expect(result.data.errorDetails).toBeNull();
    }
  });

  it("surfaces success=false with errorDetails", async () => {
    const { client } = fakeClient({
      data: {
        bookManualJournalEntry: {
          success: false,
          aggregateVersion: 0,
          errorDetails: "Unbalanced",
        },
      },
    });
    const result = await bookManualJournalEntry(client, {
      input: { description: "", valueDate: "", lines: [] },
    });
    expect(result.ok && result.data.errorDetails).toBe("Unbalanced");
  });
});

describe("overrideAiReconciliation", () => {
  it("passes the three fields and returns the status", async () => {
    const { client, mutations } = fakeClient({
      data: {
        overrideAiReconciliation: {
          success: true,
          reconciledAt: "2026-01-01T02:00:00Z",
        },
      },
    });

    const result = await overrideAiReconciliation(client, {
      bankTransactionId: "bt-1",
      matchedSystemEntityId: "se-1",
      overrideReason: "Wrong match",
    });

    expect(mutations[0]?.variables).toMatchObject({
      bankTransactionId: "bt-1",
      matchedSystemEntityId: "se-1",
      overrideReason: "Wrong match",
    });
    expect(result.ok && result.data.reconciledAt).toBe("2026-01-01T02:00:00Z");
  });
});

describe("classifyError / operation error handling", () => {
  it("classifies a 401 response as an authentication error (Req 1.3)", () => {
    const error = new CombinedError({
      networkError: undefined,
      response: { status: 401 } as Response,
    });
    expect(classifyError(error).kind).toBe("authentication");
  });

  it("classifies a 403 response as an authorization error (Req 1.4)", async () => {
    const error = new CombinedError({ response: { status: 403 } as Response });
    const { client } = fakeClient({ error });
    const result = await getAccountBalances(client);
    expect(result.ok).toBe(false);
    if (!result.ok) {
      expect(result.kind).toBe("authorization");
    }
  });

  it("classifies an UNAUTHENTICATED GraphQL code as authentication", () => {
    const error = new CombinedError({
      graphQLErrors: [{ message: "no token", extensions: { code: "UNAUTHENTICATED" } } as never],
    });
    expect(classifyError(error).kind).toBe("authentication");
  });

  it("classifies a network failure as a network error", () => {
    const error = new CombinedError({ networkError: new Error("offline") });
    expect(classifyError(error).kind).toBe("network");
  });
});
