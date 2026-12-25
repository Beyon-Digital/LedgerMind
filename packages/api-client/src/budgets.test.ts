import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

import { afterEach, describe, expect, it, vi } from "vitest";

import { budgets, budgetTable } from "./budgets";
import { configureClientEnvironment, resetClientEnvironment } from "./env";
import { reports } from "./reports";

const BASE = "http://test.local/api/v2/finance";

function serve(body: unknown) {
  const mock = vi.fn().mockImplementation(async () => {
    return new Response(JSON.stringify(body), {
      status: 200,
      headers: { "content-type": "application/json" },
    });
  });
  configureClientEnvironment({
    apiBaseUrl: "http://test.local",
    getAccessToken: () => "t",
    getTenantId: () => "tenant-1",
    fetchImpl: mock as unknown as typeof fetch,
  });
  return (call = 0) => {
    const [url, init] = mock.mock.calls[call] as [string, RequestInit];
    return {
      url: url.replace(BASE, ""),
      method: init.method,
      body: init.body ? JSON.parse(init.body as string) : undefined,
    };
  };
}

afterEach(resetClientEnvironment);

describe("budgets client", () => {
  it("lays the comparison out as the server's file does", () => {
    const fixture = JSON.parse(
      readFileSync(
        fileURLToPath(
          new URL(
            "../../../apps/core/tests/fixtures/report_tables/budget_vs_actual.json",
            import.meta.url,
          ),
        ),
        "utf8",
      ),
    );
    const [data] = fixture.pages;
    expect(budgetTable(data)?.rows).toEqual(fixture.expected.table.rows);
    expect(budgetTable({ ...data, accounts: [] })).toBeNull();
  });

  it("asks for a revision and a range of periods only when given", async () => {
    const sent = serve({ ok: true, data: { items: [] } });
    await budgets.compare({ budget_id: "b" });
    await budgets.compare({
      budget_id: "b",
      revision: 2,
      from_period: 1,
      to_period: 3,
    });
    await budgets.get("b", 1);
    await budgets.prefill({ fiscal_year_id: "y", uplift: "5.5" });
    expect(await budgets.list()).toEqual([]);
    await reports.file({ report: "budget_vs_actual", budget_id: "b" }, "csv");
    const read = "/reads/reporting";
    expect([0, 1, 2, 3, 4, 5].map((call) => sent(call).url)).toEqual([
      `${read}/budget_vs_actual?budget_id=b`,
      `${read}/budget_vs_actual?budget_id=b&revision=2&from_period=1&to_period=3`,
      `${read}/get_budget?budget_id=b&revision=1`,
      `${read}/budget_prefill?fiscal_year_id=y&uplift=5.5`,
      `${read}/list_budgets`,
      `${read}/export?report=budget_vs_actual&budget_id=b&format=csv`,
    ]);
  });

  it("previews in a body and saves with the caller's key", async () => {
    const lines = [{ account_id: "a", amounts: ["10.0000", "0.0000"] }];
    const preview = serve({ ok: true, data: { lines: [] } });
    await budgets.preview({ fiscal_year_id: "y", lines });
    expect(preview()).toEqual({
      url: "/reads/reporting/preview_budget",
      method: "POST",
      body: { fiscal_year_id: "y", lines },
    });
    const saved = serve({
      ok: true,
      receipt: { state: "SUCCEEDED", result: { revision: 2 } },
      effects: [],
    });
    const input = { budget_id: "b", expected_revision: 1, lines };
    expect(await budgets.revise(input, "key-1")).toEqual({ revision: 2 });
    expect(saved()).toMatchObject({
      url: "/commands/reporting.budget.revise",
      body: { idempotency_key: "key-1", payload: input },
    });
  });
});
