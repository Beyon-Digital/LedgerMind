import { afterEach, beforeEach, expect, it, vi } from "vitest";

import "./accounting-api"; // side-effect: wires configureClientEnvironment for requestJson
import { clearWorkspace, resolveActiveWorkspace } from "./active-workspace";
import {
  listCashAccounts,
  listForecastRuns,
  listScenarioEvaluations,
  listTreasurySuggestions,
} from "./workbench";

beforeEach(() => {
  localStorage.clear();
  clearWorkspace();
  resolveActiveWorkspace({
    active_tenant_context: "tenant-a",
    tenant_mappings: [{ tenant_id: "tenant-a", schema_name: "a", scopes: [] }],
  } as unknown as Parameters<typeof resolveActiveWorkspace>[0]);
});
afterEach(() => {
  vi.unstubAllGlobals();
  clearWorkspace();
});

it.each([
  ["forecasts", () => listForecastRuns("book-1")],
  ["suggestions", () => listTreasurySuggestions("book-1")],
  ["scenarios", () => listScenarioEvaluations("book-1")],
  ["accounts", () => listCashAccounts("book-1")],
])("names the book in the header when it reads treasury %s", async (_, read) => {
  const fetchMock = vi.fn<(url: string, init?: RequestInit) => Promise<Response>>(
    async () =>
      new Response(JSON.stringify({ ok: true, data: {} }), {
        status: 200,
        headers: { "content-type": "application/json" },
      }),
  );
  vi.stubGlobal("fetch", fetchMock);
  expect(await read()).toEqual([]);
  const call = fetchMock.mock.calls.find(([url]) => String(url).includes("/reads/treasury/"));
  expect(new Headers(call?.[1]?.headers).get("x-book-id")).toBe("book-1");
});
