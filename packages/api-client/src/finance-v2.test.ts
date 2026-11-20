import { afterEach, describe, expect, it, vi } from "vitest";

import { AI_ACTIVITY_CHANNELS, AI_ACTIVITY_OUTCOMES } from "./activity";
import { COMING_UP_KINDS } from "./autonomy";
import { configureClientEnvironment, resetClientEnvironment } from "./env";
import { ApiError } from "./errors";
import { financeV2Api, financeV2 } from "./finance-v2";

const BASE = "http://test.local";

function wire(fetchImpl: typeof fetch | undefined) {
  configureClientEnvironment({
    apiBaseUrl: BASE,
    getAccessToken: () => "t",
    getTenantId: () => "tenant-1",
    fetchImpl,
  });
}

function jsonResponse(status: number, body: unknown): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

const RECEIPT = {
  command_id: "11111111-1111-4111-8111-111111111111",
  operation: "journal.post",
  contract_version: 1,
  idempotency_key: "k-1",
  payload_digest: "d",
  principal_kind: "USER",
  principal_id: "22222222-2222-4222-8222-222222222222",
  membership_id: null,
  entity_id: "33333333-3333-4333-8333-333333333333",
  book_id: null,
  claim_id: "44444444-4444-4444-8444-444444444444",
  channel: "rest",
  state: "COMMITTED",
  result: null,
  error_code: null,
  error_reason: null,
  business_ids: {},
  correlation_id: null,
  causation_id: null,
  created_at: "2026-10-05T00:00:00+00:00",
  completed_at: "2026-10-05T00:00:01+00:00",
};

const EXECUTION = { receipt: RECEIPT, effects: [] };

afterEach(resetClientEnvironment);

describe("finance-v2 typed client", () => {
  it("posts the envelope verbatim: caller-owned idempotency key + payload", async () => {
    const fetchMock = vi.fn().mockResolvedValue(jsonResponse(200, EXECUTION));
    wire(fetchMock as unknown as typeof fetch);

    const input = {
      accounting_date: "2026-10-05",
      description: "d",
      lines: [{ account_number: "1000", debit: "10.0000", credit: "0.0000" }],
    };
    const res = await financeV2Api.journalPost(input as never, "idem-42");

    expect(res.receipt.operation).toBe("journal.post");
    const [url, init] = fetchMock.mock.calls[0] as unknown as [
      string,
      RequestInit,
    ];
    expect(url).toBe(`${BASE}/api/v2/finance/commands/journal.post`);
    expect(init.method).toBe("POST");
    expect(JSON.parse(init.body as string)).toEqual({
      idempotency_key: "idem-42",
      payload: input,
    });
  });

  it("posts journal.reverse with the journal and an optional date, key owned by the caller", async () => {
    const fetchMock = vi.fn().mockResolvedValue(jsonResponse(200, EXECUTION));
    wire(fetchMock as unknown as typeof fetch);

    const input = {
      journal_id: "55555555-5555-4555-8555-555555555555",
      accounting_date: "2026-10-06",
    };
    await financeV2Api.journalReverse(input, "undo-1");

    const [url, init] = fetchMock.mock.calls[0] as unknown as [
      string,
      RequestInit,
    ];
    expect(url).toBe(`${BASE}/api/v2/finance/commands/journal.reverse`);
    expect(init.method).toBe("POST");
    expect(JSON.parse(init.body as string)).toEqual({
      idempotency_key: "undo-1",
      payload: input,
    });
  });

  it("posts agent.activity.undo and acknowledge with the caller's key and reads done_for_you unwrapped", async () => {
    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce(jsonResponse(200, EXECUTION))
      .mockResolvedValueOnce(jsonResponse(200, EXECUTION))
      .mockResolvedValueOnce(
        jsonResponse(200, {
          ok: true,
          data: {
            items: [],
            next_cursor: null,
            unreviewed: 0,
            window_days: 30,
          },
        }),
      );
    wire(fetchMock as unknown as typeof fetch);

    const approval = "66666666-6666-4666-8666-666666666666";
    await financeV2Api.agentActivityUndo(
      { approval_id: approval, accounting_date: "2026-10-06" },
      "undo-1",
    );
    await financeV2Api.agentActivityAcknowledge(
      { approval_id: approval },
      "ack-1",
    );
    const page = await financeV2Api.reads.doneForYou({
      limit: 20,
      cursor: "abc",
    });
    expect(page).toEqual({
      items: [],
      next_cursor: null,
      unreviewed: 0,
      window_days: 30,
    });

    const calls = fetchMock.mock.calls as unknown as [
      [string, RequestInit],
      [string, RequestInit],
      [string, RequestInit],
    ];
    expect(calls[0][0]).toBe(
      `${BASE}/api/v2/finance/commands/agent.activity.undo`,
    );
    expect(JSON.parse(calls[0][1].body as string)).toEqual({
      idempotency_key: "undo-1",
      payload: { approval_id: approval, accounting_date: "2026-10-06" },
    });
    expect(calls[1][0]).toBe(
      `${BASE}/api/v2/finance/commands/agent.activity.acknowledge`,
    );
    expect(JSON.parse(calls[1][1].body as string)).toEqual({
      idempotency_key: "ack-1",
      payload: { approval_id: approval },
    });
    expect(calls[2][0]).toBe(
      `${BASE}/api/v2/finance/reads/copilot/done_for_you?limit=20&cursor=abc`,
    );
  });

  it("reads ai_activity unwrapped with its filters on the query string", async () => {
    const fetchMock = vi.fn().mockResolvedValueOnce(
      jsonResponse(200, {
        ok: true,
        data: { items: [], next_cursor: "next" },
      }),
    );
    wire(fetchMock as unknown as typeof fetch);

    const page = await financeV2Api.reads.aiActivity({
      outcome: "held",
      channel: "MCP",
      from: "2026-11-01",
      to: "2026-11-19",
      limit: 25,
      cursor: "abc",
    });
    expect(page).toEqual({ items: [], next_cursor: "next" });
    const calls = fetchMock.mock.calls as unknown as [[string, RequestInit]];
    expect(calls[0][0]).toBe(
      `${BASE}/api/v2/finance/reads/copilot/ai_activity?outcome=held&channel=MCP&from=2026-11-01&to=2026-11-19&limit=25&cursor=abc`,
    );
    expect(AI_ACTIVITY_OUTCOMES).toHaveLength(12);
    expect(new Set(AI_ACTIVITY_OUTCOMES).size).toBe(12);
    expect(AI_ACTIVITY_CHANNELS).toEqual(["CHAT", "REST", "MCP", "TRIGGER"]);
  });

  it("posts agent.suggestion.reject with the caller's key and reads needs_you unwrapped", async () => {
    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce(jsonResponse(200, EXECUTION))
      .mockResolvedValueOnce(
        jsonResponse(200, {
          ok: true,
          data: { items: [], next_cursor: null, count: 0 },
        }),
      );
    wire(fetchMock as unknown as typeof fetch);

    const suggestion = "77777777-7777-4777-8777-777777777777";
    await financeV2Api.agentSuggestionReject(
      { suggestion_id: suggestion },
      "reject-1",
    );
    const page = await financeV2Api.reads.needsYou({
      limit: 5,
      cursor: "abc",
    });
    expect(page).toEqual({ items: [], next_cursor: null, count: 0 });

    const calls = fetchMock.mock.calls as unknown as [
      [string, RequestInit],
      [string, RequestInit],
    ];
    expect(calls[0][0]).toBe(
      `${BASE}/api/v2/finance/commands/agent.suggestion.reject`,
    );
    expect(JSON.parse(calls[0][1].body as string)).toEqual({
      idempotency_key: "reject-1",
      payload: { suggestion_id: suggestion },
    });
    expect(calls[1][0]).toBe(
      `${BASE}/api/v2/finance/reads/workflow/needs_you?limit=5&cursor=abc`,
    );
  });

  it("posts workflow.policy.apply_preset with the caller's key and the cap as text, and reads autonomy and coming_up unwrapped", async () => {
    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce(jsonResponse(200, EXECUTION))
      .mockResolvedValueOnce(
        jsonResponse(200, {
          ok: true,
          data: { preset: "review_everything", revision: 3 },
        }),
      )
      .mockResolvedValueOnce(
        jsonResponse(200, {
          ok: true,
          data: {
            today: "2026-11-20",
            days: 30,
            timezone: "Asia/Kolkata",
            count: 0,
            items: [],
          },
        }),
      )
      .mockResolvedValueOnce(
        jsonResponse(200, {
          ok: true,
          data: {
            today: "2026-11-20",
            days: 14,
            timezone: "UTC",
            count: 0,
            items: [],
          },
        }),
      );
    wire(fetchMock as unknown as typeof fetch);

    await financeV2Api.workflowPolicyApplyPreset(
      {
        preset: "routine_on_its_own",
        cap: "5000.5",
        currency: "INR",
        expected_policy_revision: 3,
      },
      "preset-1",
    );
    const autonomy = await financeV2Api.reads.autonomy();
    expect(autonomy).toEqual({ preset: "review_everything", revision: 3 });
    const page = await financeV2Api.reads.comingUp({ days: 30 });
    expect(page.days).toBe(30);
    expect(page.items).toEqual([]);
    await financeV2Api.reads.comingUp();

    const calls = fetchMock.mock.calls as unknown as [
      [string, RequestInit],
      [string, RequestInit],
      [string, RequestInit],
      [string, RequestInit],
    ];
    expect(calls[0][0]).toBe(
      `${BASE}/api/v2/finance/commands/workflow.policy.apply_preset`,
    );
    const sent = JSON.parse(calls[0][1].body as string);
    expect(sent).toEqual({
      idempotency_key: "preset-1",
      payload: {
        preset: "routine_on_its_own",
        cap: "5000.5",
        currency: "INR",
        expected_policy_revision: 3,
      },
    });
    expect(typeof sent.payload.cap).toBe("string");
    expect(calls[1][0]).toBe(`${BASE}/api/v2/finance/reads/workflow/autonomy`);
    expect(calls[2][0]).toBe(
      `${BASE}/api/v2/finance/reads/reporting/coming_up?days=30`,
    );
    expect(calls[3][0]).toBe(
      `${BASE}/api/v2/finance/reads/reporting/coming_up`,
    );
    expect(COMING_UP_KINDS).toHaveLength(7);
    expect(new Set(COMING_UP_KINDS).size).toBe(7);
  });

  it("posts workflow.inbox.mark_seen with the caller's key and reads inbox_state unwrapped", async () => {
    const state = {
      seen_through: null,
      unseen_count: 2,
      count: 2,
      newest: [],
    };
    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce(jsonResponse(200, EXECUTION))
      .mockResolvedValueOnce(jsonResponse(200, { ok: true, data: state }));
    wire(fetchMock as unknown as typeof fetch);

    await financeV2Api.workflowInboxMarkSeen(
      { seen_through: "2026-11-20T06:30:00.123456+00:00" },
      "seen-1",
    );
    expect(await financeV2Api.reads.inboxState()).toEqual(state);

    const calls = fetchMock.mock.calls as unknown as [
      [string, RequestInit],
      [string, RequestInit],
    ];
    expect(calls[0][0]).toBe(
      `${BASE}/api/v2/finance/commands/workflow.inbox.mark_seen`,
    );
    expect(JSON.parse(calls[0][1].body as string)).toEqual({
      idempotency_key: "seen-1",
      payload: { seen_through: "2026-11-20T06:30:00.123456+00:00" },
    });
    expect(calls[1][0]).toBe(
      `${BASE}/api/v2/finance/reads/workflow/inbox_state`,
    );
  });

  it("covers the mounted command surface mechanically (one method per op)", () => {
    // 298 mounted generated ops + the hand-written journal.post and
    // journal.reverse claim-mint handlers and the person-only agent.activity
    // and agent.suggestion commands.
    expect(Object.keys(financeV2.commands).length).toBe(298);
    expect(typeof financeV2Api.journalPost).toBe("function");
    expect(typeof financeV2Api.journalReverse).toBe("function");
    expect(typeof financeV2Api.agentActivityUndo).toBe("function");
    expect(typeof financeV2Api.agentActivityAcknowledge).toBe("function");
    expect(typeof financeV2Api.agentSuggestionReject).toBe("function");
    expect(typeof financeV2Api.workflowPolicyApplyPreset).toBe("function");
    expect(Object.keys(financeV2.reads).length).toBeGreaterThanOrEqual(200);
  });

  it("reads encode query params deterministically", async () => {
    const fetchMock = vi
      .fn()
      .mockImplementation(() =>
        Promise.resolve(jsonResponse(200, { items: [], next_cursor: null })),
      );
    wire(fetchMock as unknown as typeof fetch);

    await financeV2.reads.readCloseListDefinitions({ book_id: "b1" });
    const [url] = fetchMock.mock.calls[0] as unknown as [string, RequestInit];
    expect(url).toBe(
      `${BASE}/api/v2/finance/reads/close/list_definitions?book_id=b1`,
    );
  });

  it("commandWithRecovery retries with the SAME key, then resolves the recorded outcome", async () => {
    const fetchMock = vi
      .fn()
      // first attempt: transport failure
      .mockRejectedValueOnce(new ApiError(0, "network", "timeout"))
      // same-key replay: transport failure again
      .mockRejectedValueOnce(new ApiError(0, "network", "timeout"))
      // outcome lookup: the command had in fact committed
      .mockResolvedValueOnce(
        jsonResponse(200, {
          found: true,
          status: "committed",
          receipt: RECEIPT,
          effects: [],
        }),
      );
    wire(fetchMock as unknown as typeof fetch);

    const res = await financeV2Api.commandWithRecovery(
      "journal.post",
      {},
      "key-stable",
    );
    expect(res.recovered).toBe(true);
    expect(res.receipt.command_id).toBe(RECEIPT.command_id);

    const calls = fetchMock.mock.calls as [string, RequestInit][];
    expect(calls).toHaveLength(3);
    for (const [url, init] of calls.slice(0, 2)) {
      expect(url).toBe(`${BASE}/api/v2/finance/commands/journal.post`);
      expect(JSON.parse(init.body as string).idempotency_key).toBe(
        "key-stable",
      );
    }
    expect(calls[2]?.[0]).toBe(
      `${BASE}/api/v2/finance/outcomes/journal.post/key-stable`,
    );
  });

  it("commandWithRecovery rethrows when no outcome was recorded", async () => {
    const fetchMock = vi
      .fn()
      .mockRejectedValueOnce(new ApiError(0, "network", "reset"))
      .mockRejectedValueOnce(new ApiError(0, "network", "reset"))
      .mockResolvedValueOnce(
        jsonResponse(200, { found: false, status: "unknown_or_ambiguous" }),
      );
    wire(fetchMock as unknown as typeof fetch);

    await expect(
      financeV2Api.commandWithRecovery("journal.post", {}, "k-x"),
    ).rejects.toThrow(ApiError);
  });

  it("outcome + capabilities + provisioning paths are stable", async () => {
    const fetchMock = vi
      .fn()
      .mockImplementation(() => Promise.resolve(jsonResponse(200, {})));
    wire(fetchMock as unknown as typeof fetch);

    await financeV2Api.outcome("ar.apply_payment", "k");
    await financeV2Api.outcomeByCommandId("cmd-1");
    await financeV2Api.capabilities();
    await financeV2Api.entities();
    await financeV2Api.reads.bookHead("b-1");
    const urls = (fetchMock.mock.calls as [string, RequestInit][]).map(
      ([u]) => u,
    );
    expect(urls).toEqual([
      `${BASE}/api/v2/finance/outcomes/ar.apply_payment/k`,
      `${BASE}/api/v2/finance/outcomes/by-id/cmd-1`,
      `${BASE}/api/v2/finance/capabilities`,
      `${BASE}/api/v2/finance/identity/entities`,
      `${BASE}/api/v2/finance/reads/core/book_head?book_id=b-1`,
    ]);
  });
});
