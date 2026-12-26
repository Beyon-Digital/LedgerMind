import { afterEach, describe, expect, it, vi } from "vitest";

import { configureClientEnvironment, resetClientEnvironment } from "./env";
import { ApiError } from "./errors";
import { exportProblems, paymentRuns } from "./payment-runs";

const BASE = "http://test.local";
const RUN = { run_id: "r-1", status: "DRAFT", control_total: "12500.5000" };

function serve(...responses: (Response | Error)[]) {
  const fetchMock = vi.fn();
  for (const r of responses) {
    if (r instanceof Error) fetchMock.mockRejectedValueOnce(r);
    else fetchMock.mockResolvedValueOnce(r);
  }
  configureClientEnvironment({
    apiBaseUrl: BASE,
    getAccessToken: () => "t",
    getTenantId: () => "tenant-1",
    fetchImpl: fetchMock as unknown as typeof fetch,
  });
  return fetchMock;
}

function json(status: number, body: unknown): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

const committed = (result: unknown) =>
  json(200, {
    ok: true,
    receipt: { state: "SUCCEEDED", result },
    effects: [],
  });

const sent = (mock: ReturnType<typeof serve>, call = 0) => {
  const [url, init] = mock.mock.calls[call] as [string, RequestInit];
  return {
    url,
    body: init.body ? JSON.parse(init.body as string) : undefined,
  };
};

afterEach(resetClientEnvironment);

describe("payment runs client", () => {
  it("reads candidates, runs and one run from their envelopes", async () => {
    const mock = serve(
      json(200, { ok: true, data: { groups: [{ count: 2 }] } }),
      json(200, { ok: true, data: { items: [RUN] } }),
      json(200, { ok: true, data: RUN }),
    );
    expect(await paymentRuns.candidates()).toEqual([{ count: 2 }]);
    expect(await paymentRuns.list({ status: "EXPORTED" })).toEqual([RUN]);
    expect(await paymentRuns.get("r-1")).toEqual(RUN);
    const reads = `${BASE}/api/v2/finance/reads/payments`;
    expect(sent(mock, 0).url).toBe(`${reads}/run_candidates`);
    expect(sent(mock, 1).url).toBe(`${reads}/list_runs?status=EXPORTED`);
    expect(sent(mock, 2).url).toBe(`${reads}/get_run?run_id=r-1`);
  });

  it("pages the payments waiting to be recorded", async () => {
    const page = { items: [{ payment_run_line_id: "l-1" }], next_cursor: "n" };
    const mock = serve(
      json(200, { ok: true, data: page }),
      json(200, { ok: true, data: { items: [], next_cursor: null } }),
    );
    expect(await paymentRuns.waiting()).toEqual(page);
    await paymentRuns.waiting({ bankAccountId: "b", cursor: "n", limit: 20 });
    const url = `${BASE}/api/v2/finance/reads/payments/list_waiting`;
    expect(sent(mock, 0).url).toBe(url);
    expect(sent(mock, 1).url).toBe(
      `${url}?bank_account_id=b&cursor=n&limit=20`,
    );
  });

  it("creates a run with the caller's key and returns the run", async () => {
    const mock = serve(committed(RUN));
    const input = {
      book_id: "b",
      bank_account_id: "a",
      pay_date: "2026-01-05",
      format: "IN_NEFT_RTGS_CSV" as const,
      intent_ids: ["i-1", "i-2"],
    };
    expect(await paymentRuns.create(input, "k-1")).toEqual(RUN);
    expect(sent(mock)).toEqual({
      url: `${BASE}/api/v2/finance/commands/payments.run.create`,
      body: { idempotency_key: "k-1", payload: input },
    });
  });

  it("retries an export whose answer was lost with the same key", async () => {
    const mock = serve(new TypeError("reset"), committed(RUN));
    const input = { run_id: "r-1", expected_version: 3 };
    expect(await paymentRuns.export(input, "k-9")).toEqual(RUN);
    expect(mock).toHaveBeenCalledTimes(2);
    expect(sent(mock, 1)).toEqual(sent(mock, 0));
    expect(sent(mock, 0).body.idempotency_key).toBe("k-9");
  });

  it("downloads the file with its name and digest", async () => {
    const mock = serve(
      new Response("<Document/>", {
        status: 200,
        headers: {
          "content-type": "application/xml; charset=utf-8",
          "content-disposition":
            'attachment; filename="payment-run-2026-01-05-ab.xml"',
          "x-file-sha256": "ab".repeat(32),
        },
      }),
    );
    const file = await paymentRuns.download("r-1", "k-2");
    expect(file.file_name).toBe("payment-run-2026-01-05-ab.xml");
    expect(file.sha256).toBe("ab".repeat(32));
    expect(await file.blob.text()).toBe("<Document/>");
    expect(sent(mock).body).toEqual({
      idempotency_key: "k-2",
      payload: { run_id: "r-1" },
    });
  });

  it("confirms a payment through the ordinary categorise command", async () => {
    const mock = serve(committed({ journal_id: "j" }));
    const input = {
      bank_line_id: "l",
      book_id: "b",
      payment_run_line_id: "p",
    };
    await paymentRuns.confirmPayment(input, "k-3");
    expect(sent(mock)).toEqual({
      url: `${BASE}/api/v2/finance/commands/banking.line.categorize`,
      body: { idempotency_key: "k-3", payload: input },
    });
  });

  it("names the lines a refused export lists", async () => {
    serve(
      json(403, {
        error: {
          code: "FORBIDDEN",
          reason:
            "lines_not_exportable:l-1:approval_expired;l-2:ifsc_invalid;and_3_more",
          next_action: "remove these payments from the run",
        },
      }),
    );
    const error = await paymentRuns
      .export({ run_id: "r-1", expected_version: 1 }, "k")
      .catch((e: unknown) => e);
    expect(error).toBeInstanceOf(ApiError);
    expect(exportProblems(error)).toEqual([
      { line_id: "l-1", reason: "approval_expired" },
      { line_id: "l-2", reason: "ifsc_invalid" },
    ]);
    expect(exportProblems(new Error("lines_not_exportable:l-1:x"))).toEqual([]);
    expect(
      exportProblems(new ApiError(403, "forbidden", "[FORBIDDEN] other")),
    ).toEqual([]);
  });
});
