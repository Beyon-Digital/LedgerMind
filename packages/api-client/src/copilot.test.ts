import { afterEach, describe, expect, it, vi } from "vitest";

import { copilotApi, isInsufficientCredits } from "./copilot";
import { ApiError } from "./errors";
import { configureClientEnvironment, resetClientEnvironment } from "./env";

afterEach(resetClientEnvironment);

function configure(fetchMock: ReturnType<typeof vi.fn>): void {
  configureClientEnvironment({
    apiBaseUrl: "http://test.local",
    getAccessToken: () => "token",
    getTenantId: () => "tenant-a",
    fetchImpl: fetchMock as unknown as typeof fetch,
  });
}

function respond(body: unknown): Response {
  return new Response(JSON.stringify(body), {
    headers: { "content-type": "application/json" },
  });
}

describe("automatic run list", () => {
  it("asks for the caller's runs with only the filters it was given", async () => {
    const fetchMock = vi
      .fn()
      .mockImplementation(() => Promise.resolve(respond({ trigger_runs: [] })));
    configure(fetchMock);

    await copilotApi.triggerRuns();
    await copilotApi.triggerRuns({
      status: "completed",
      proposalStatus: "expired",
      since: "2026-11-12T00:00:00.000Z",
      limit: 25,
    });

    const urls = fetchMock.mock.calls.map((call) => String(call[0]));
    expect(urls[0]).toBe("http://test.local/api/v1/copilot/trigger-runs");
    const second = new URL(urls[1] ?? "");
    expect(second.pathname).toBe("/api/v1/copilot/trigger-runs");
    expect(Object.fromEntries(second.searchParams)).toEqual({
      status: "completed",
      proposal_status: "expired",
      since: "2026-11-12T00:00:00.000Z",
      limit: "25",
    });
    const headers = new Headers(fetchMock.mock.calls[0]?.[1].headers);
    expect(headers.get("x-tenant-id")).toBe("tenant-a");
  });

  it("asks for the three lists a person needs, the last two limited to the past week", async () => {
    const fetchMock = vi.fn().mockImplementation((url: string) => {
      const status = new URL(url).searchParams.get("status");
      return Promise.resolve(
        respond({ trigger_runs: [{ run_id: `run-${status}` }] }),
      );
    });
    configure(fetchMock);
    const now = Date.parse("2026-11-19T12:00:00Z");

    const runs = await copilotApi.triggerRunsNeedingAttention({}, now);

    expect(runs.map((run) => run.run_id)).toEqual([
      "run-awaiting_approval",
      "run-failed",
      "run-completed",
    ]);
    const asked = fetchMock.mock.calls.map((call) =>
      Object.fromEntries(new URL(String(call[0])).searchParams),
    );
    expect(asked).toContainEqual({ status: "awaiting_approval", limit: "50" });
    expect(asked).toContainEqual({
      status: "failed",
      since: "2026-11-12T12:00:00.000Z",
      limit: "50",
    });
    expect(asked).toContainEqual({
      status: "completed",
      proposal_status: "expired",
      since: "2026-11-12T12:00:00.000Z",
      limit: "50",
    });
  });
});

describe("accepting a suggestion", () => {
  const accept = (body: unknown) => {
    const fetchMock = vi
      .fn()
      .mockImplementation(() => Promise.resolve(respond(body)));
    configure(fetchMock);
    return { fetchMock, run: () => copilotApi.acceptSuggestion("s 1") };
  };

  it("posts to the suggestion's accept route, and resolves when the gate submitted it", async () => {
    const { fetchMock, run } = accept({
      submitted: true,
      status: { success: true },
    });
    await expect(run()).resolves.toBeUndefined();
    expect(String(fetchMock.mock.calls[0]?.[0])).toBe(
      "http://test.local/api/v1/copilot/suggestions/s%201/accept",
    );
    expect((fetchMock.mock.calls[0]?.[1] as RequestInit).method).toBe("POST");
  });

  it("throws the permission sentence when the gate denied it, even though the HTTP status was 200", async () => {
    await expect(accept({ authorization_denied: true }).run()).rejects.toThrow(
      /don’t have permission/,
    );
  });

  it("throws the gate's reason, or that nothing was changed, when it was not posted", async () => {
    await expect(
      accept({
        submitted: true,
        status: { success: false, error_details: " Period is closed " },
      }).run(),
    ).rejects.toThrow("Period is closed");
    await expect(accept({ submitted: false }).run()).rejects.toThrow(
      "The entry was not posted. Nothing was changed in your books.",
    );
  });
});

describe("answer feedback, retry and credits", () => {
  const call = (body: unknown, status = 200) => {
    const fetchMock = vi.fn().mockImplementation(() =>
      Promise.resolve(
        new Response(JSON.stringify(body), {
          status,
          headers: { "content-type": "application/json" },
        }),
      ),
    );
    configure(fetchMock);
    return fetchMock;
  };
  const sent = (fetchMock: ReturnType<typeof vi.fn>) => ({
    url: String(fetchMock.mock.calls[0]?.[0]),
    init: fetchMock.mock.calls[0]?.[1] as RequestInit,
  });

  it("puts a rating with its comment, and leaves the comment out when there is none", async () => {
    const fetchMock = call({
      message_id: "m 1",
      rating: "down",
      comment: "Wrong total",
    });
    await copilotApi.setMessageFeedback("m 1", "down", "Wrong total");
    const first = sent(fetchMock);
    expect(first.url).toBe(
      "http://test.local/api/v1/copilot/messages/m%201/feedback",
    );
    expect(first.init.method).toBe("PUT");
    expect(JSON.parse(String(first.init.body))).toEqual({
      rating: "down",
      comment: "Wrong total",
    });

    await copilotApi.setMessageFeedback("m 1", "up");
    expect(JSON.parse(String(fetchMock.mock.calls[1]?.[1].body))).toEqual({
      rating: "up",
    });
  });

  it("deletes a rating to clear it", async () => {
    const fetchMock = call({ message_id: "m-1", rating: null, comment: null });
    await expect(copilotApi.clearMessageFeedback("m-1")).resolves.toEqual({
      message_id: "m-1",
      rating: null,
      comment: null,
    });
    expect(sent(fetchMock).init.method).toBe("DELETE");
  });

  it("posts a retry with no body and returns the new run", async () => {
    const fetchMock = call({ run: { id: "run-2" } });
    await expect(copilotApi.retryRun("run 1")).resolves.toEqual({
      run: { id: "run-2" },
    });
    const request = sent(fetchMock);
    expect(request.url).toBe(
      "http://test.local/api/v1/copilot/runs/run%201/retry",
    );
    expect(request.init.method).toBe("POST");
    expect(request.init.body).toBeUndefined();
  });

  it("reads the credit balance with the page size it was given", async () => {
    const fetchMock = call({
      balance: "12.500000",
      unit: "credits",
      enforced: true,
      recent: [],
      next_cursor: null,
    });
    await copilotApi.credits();
    await copilotApi.credits(5);
    expect(String(fetchMock.mock.calls[0]?.[0])).toBe(
      "http://test.local/api/v1/copilot/credits?limit=20",
    );
    expect(String(fetchMock.mock.calls[1]?.[0])).toBe(
      "http://test.local/api/v1/copilot/credits?limit=5",
    );
  });

  it("recognises a refusal for lack of credits by status or by code", async () => {
    call({ error: "INSUFFICIENT_CREDITS" }, 402);
    const refused = await copilotApi
      .startRun("c-1", { message: "hi" })
      .catch((e: unknown) => e);
    expect(isInsufficientCredits(refused)).toBe(true);
    expect(
      isInsufficientCredits(
        new ApiError(400, "validation", "x", "INSUFFICIENT_CREDITS"),
      ),
    ).toBe(true);
    expect(isInsufficientCredits(new ApiError(500, "server", "boom"))).toBe(
      false,
    );
    expect(isInsufficientCredits(new Error("INSUFFICIENT_CREDITS"))).toBe(
      false,
    );
  });
});
