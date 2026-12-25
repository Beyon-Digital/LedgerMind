import { afterEach, expect, it, vi } from "vitest";

import { setBankRulePaused } from "./bank-rules";
import { configureClientEnvironment, resetClientEnvironment } from "./env";

afterEach(resetClientEnvironment);

it("switches a rule off with the caller's key and returns the rule", async () => {
  const rule = { rule_id: "r-1", paused: true, row_version: 3 };
  const mock = vi.fn().mockResolvedValueOnce(
    new Response(
      JSON.stringify({
        ok: true,
        receipt: { state: "SUCCEEDED", result: rule },
        effects: [],
      }),
      { status: 200, headers: { "content-type": "application/json" } },
    ),
  );
  configureClientEnvironment({
    apiBaseUrl: "http://test.local",
    getAccessToken: () => "t",
    getTenantId: () => "tenant-1",
    fetchImpl: mock as unknown as typeof fetch,
  });
  const input = { rule_id: "r-1", expected_version: 2, paused: true };
  expect(await setBankRulePaused(input, "key-1")).toEqual(rule);
  const [url, init] = mock.mock.calls[0] as [string, RequestInit];
  expect(url).toBe(
    "http://test.local/api/v2/finance/commands/banking.rule.set_paused",
  );
  expect(JSON.parse(init.body as string)).toMatchObject({
    idempotency_key: "key-1",
    payload: input,
  });
});
