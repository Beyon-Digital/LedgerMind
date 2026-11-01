import { afterEach, describe, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "./env";
import { ApiError } from "./errors";
import {
  billLinesMatchTotal,
  documentApi,
  documentSuggestions,
  extractionError,
  statementCsv,
  statementCsvMapping,
} from "./documents";
import { requestJson } from "./http";

afterEach(() => {
  resetClientEnvironment();
  vi.restoreAllMocks();
});

describe("source document review", () => {
  it("uses the canonical appended version instead of a different UUID in caller-authored provenance", async () => {
    const fetchImpl = vi.fn(
      async () =>
        new Response(
          JSON.stringify({
            ok: true,
            data: {
              versions: [
                {
                  version_id: "version-appended",
                  evidence_id: "evidence",
                  media_object_id: "22222222-2222-2222-2222-222222222222",
                  content_checksum: "appended",
                },
              ],
              next_cursor: null,
            },
          }),
          { status: 200 },
        ),
    );
    configureClientEnvironment({
      apiBaseUrl: "https://example.invalid",
      getAccessToken: () => "test",
      getTenantId: () => "a",
      fetchImpl,
    });
    await expect(
      documentApi.sourceMedia({
        evidenceId: "evidence",
        evidenceVersionId: "version-appended",
        originalMediaId: "11111111-1111-1111-1111-111111111111",
        sourceRefs: [
          { page: 1, media_id: "33333333-3333-3333-3333-333333333333" },
        ],
      }),
    ).resolves.toBe("22222222-2222-2222-2222-222222222222");
    expect(fetchImpl).toHaveBeenCalledOnce();
  });

  it("follows canonical version pages for a legacy run instead of displaying the newest or original source", async () => {
    const urls: string[] = [];
    configureClientEnvironment({
      apiBaseUrl: "https://example.invalid",
      getAccessToken: () => "test",
      getTenantId: () => "a",
      fetchImpl: vi.fn(async (url) => {
        urls.push(String(url));
        const second =
          new URL(String(url)).searchParams.get("cursor") === "next-page";
        return new Response(
          JSON.stringify({
            ok: true,
            data: second
              ? {
                  versions: [
                    {
                      version_id: "version-reviewed",
                      evidence_id: "evidence",
                      media_object_id: "22222222-2222-2222-2222-222222222222",
                      content_checksum: "reviewed",
                    },
                  ],
                  next_cursor: null,
                }
              : {
                  versions: [
                    {
                      version_id: "version-newest",
                      evidence_id: "evidence",
                      media_object_id: "33333333-3333-3333-3333-333333333333",
                      content_checksum: "newest",
                    },
                  ],
                  next_cursor: "next-page",
                },
          }),
          { status: 200 },
        );
      }),
    });
    await expect(
      documentApi.sourceMedia({
        evidenceId: "evidence",
        evidenceVersionId: "version-reviewed",
        originalMediaId: "11111111-1111-1111-1111-111111111111",
        originalChecksum: "original",
      }),
    ).resolves.toBe("22222222-2222-2222-2222-222222222222");
    expect(urls).toHaveLength(2);
    expect(new URL(urls[1]!).searchParams.get("cursor")).toBe("next-page");
  });

  it("refuses an unavailable version binding or malformed media id instead of opening a different original", async () => {
    configureClientEnvironment({
      apiBaseUrl: "https://example.invalid",
      getAccessToken: () => "test",
      getTenantId: () => "a",
      fetchImpl: vi.fn(
        async () =>
          new Response(
            JSON.stringify({
              ok: true,
              data: {
                versions: [
                  {
                    version_id: "version-reviewed",
                    evidence_id: "evidence",
                    media_object_id: null,
                    content_checksum: "appended",
                  },
                ],
                next_cursor: null,
              },
            }),
            { status: 200 },
          ),
      ),
    });
    await expect(
      documentApi.sourceMedia({
        evidenceId: "evidence",
        evidenceVersionId: "version-reviewed",
        sourceRefs: [{ media_id: "../../other-source" }],
        originalMediaId: "11111111-1111-1111-1111-111111111111",
        originalChecksum: "original",
      }),
    ).rejects.toThrow("source for this extraction version is unavailable");
    await expect(
      documentApi.sourceMedia({
        evidenceId: "evidence",
        originalMediaId: "media-not-a-uuid",
      }),
    ).rejects.toThrow("source for this extraction version is unavailable");
  });

  it("does not turn AI numeric amounts into exact money or drop uncertain transactions", () => {
    const value = documentSuggestions({
      suggestions: {
        declared_total: 19.99,
        statement: {
          transactions: [
            { date: "2026-10-01", amount: 19.99 },
            { date: "2026-10-02", amount: "-25.0000", currency: "INR" },
          ],
        },
      },
    });
    expect(value.declared_total).toBeUndefined();
    expect(value.statement.transactions).toHaveLength(2);
    expect(value.statement.transactions[0]?.amount).toBe("");
    expect(value.statement.transactions[1]?.amount).toBe("-25.0000");
    const partial = documentSuggestions({
      suggestions: {
        line_items: [{ description: "Item", quantity: "1", unit_price: 25 }],
      },
    });
    expect(partial.line_items).toEqual([
      { description: "Item", quantity: "1", unit_price: "" },
    ]);
  });
  it("compares large invoice line totals without browser float rounding", () => {
    expect(
      billLinesMatchTotal(
        [
          {
            description: "A",
            quantity: "2",
            unit_price: "9007199254740993.0001",
          },
        ],
        "18014398509481986.0002",
      ),
    ).toBe(true);
    expect(
      billLinesMatchTotal(
        [{ description: "A", quantity: "2", unit_price: "0.1000" }],
        "0.3000",
      ),
    ).toBe(false);
    expect(billLinesMatchTotal([], "1.00001")).toBe(false);
  });
  it("escapes statement text and declares the signed amount mapping explicitly", () => {
    const csv = statementCsv([
      {
        date: "2026-10-01",
        description: 'A, "B"\nC',
        reference: "original",
        amount: "-100.0000",
        currency: "INR",
      },
    ]);
    expect(csv).toContain('"A, ""B""\nC"');
    expect(csv).toContain('"-100.0000"');
    expect(statementCsvMapping.sign_rule.negative_is_debit).toBe(true);
  });
  it("blocks uncertain statement amounts instead of guessing or importing a subset", () => {
    expect(() =>
      statementCsv([
        {
          date: "2026-10-01",
          description: "Uncertain",
          reference: "",
          amount: "",
          currency: "INR",
        },
      ]),
    ).toThrow("transaction 1");
    expect(() => statementCsv([])).toThrow("No transaction");
  });
  it("explains an absent extraction route without losing the uploaded source", () => {
    expect(
      extractionError(
        new ApiError(404, "not_found", "Could not load live data (404)."),
      ),
    ).toContain("Your uploaded document is saved");
  });
  it("retains v1 error codes so unavailable models remain distinguishable", async () => {
    configureClientEnvironment({
      apiBaseUrl: "https://example.invalid",
      getAccessToken: () => "test",
      getTenantId: () => "a",
      fetchImpl: vi.fn().mockResolvedValue(
        new Response(
          JSON.stringify({
            error: {
              code: "OCR_MODELS_UNAVAILABLE",
              message: "Models unavailable",
            },
          }),
          { status: 503 },
        ),
      ),
    });
    await expect(
      requestJson("/api/v1/media/x/extract", { method: "POST" }),
    ).rejects.toMatchObject({ code: "OCR_MODELS_UNAVAILABLE", status: 503 });
  });
  it("replays the same canonical start identity after a network interruption", async () => {
    const bodies: string[] = [];
    const fetchImpl = vi
      .fn()
      .mockImplementation(async (_url: unknown, init: RequestInit) => {
        bodies.push(String(init.body));
        if (bodies.length === 1) throw new TypeError("Failed to fetch");
        return new Response(
          JSON.stringify({
            receipt: { result: { job_id: "job", evidence_id: "evidence" } },
            effects: [],
          }),
          { status: 200 },
        );
      });
    configureClientEnvironment({
      apiBaseUrl: "https://example.invalid",
      getAccessToken: () => "test",
      getTenantId: () => "a",
      fetchImpl,
    });
    expect((await documentApi.start("evidence", false)).job_id).toBe("job");
    expect(bodies).toHaveLength(2);
    expect(bodies[0]).toBe(bodies[1]);
  });
});
