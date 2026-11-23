import { afterEach, describe, expect, it, vi } from "vitest";

import { copilotApi } from "./copilot";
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
