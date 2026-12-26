import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

import { afterEach, describe, expect, it, vi } from "vitest";

import { configureClientEnvironment, resetClientEnvironment } from "./env";
import { cashFlowTable, reports } from "./reports";

const BASE = "http://test.local/api/v2/finance";

function serve(response: Response) {
  const mock = vi.fn().mockResolvedValueOnce(response);
  configureClientEnvironment({
    apiBaseUrl: "http://test.local",
    getAccessToken: () => "t",
    getTenantId: () => "tenant-1",
    fetchImpl: mock as unknown as typeof fetch,
  });
  return () => mock.mock.calls[0] as [string, RequestInit];
}

const json = (body: unknown) =>
  new Response(JSON.stringify(body), {
    status: 200,
    headers: { "content-type": "application/json" },
  });

afterEach(resetClientEnvironment);

describe("reports client", () => {
  it("lays the cash-flow statement out as the server's file does", () => {
    const fixture = JSON.parse(
      readFileSync(
        fileURLToPath(
          new URL(
            "../../../apps/core/tests/fixtures/report_tables/cash_flow.json",
            import.meta.url,
          ),
        ),
        "utf8",
      ),
    );
    const table = cashFlowTable(fixture.pages[0]);
    expect(table?.rows).toEqual(fixture.expected.table.rows);
    expect(
      table?.columns.map((c) => ({
        label: c.label,
        money: c.money === true,
      })),
    ).toEqual(fixture.expected.table.columns);
    const section = { lines: [], total: "0.0000" };
    expect(
      cashFlowTable({
        ...fixture.pages[0],
        net_profit: "0.0000",
        cash_accounts: [],
        operating: section,
        investing: section,
        financing: section,
      }),
    ).toBeNull();
  });

  it("reads the statement for its period and the classes", async () => {
    const flow = serve(json({ ok: true, data: { net_change: "1.0000" } }));
    expect(
      await reports.cashFlow({ start: "2026-04-01", end: "2026-04-30" }),
    ).toEqual({ net_change: "1.0000" });
    expect(flow()[0]).toBe(
      `${BASE}/reads/reporting/cash_flow?start=2026-04-01&end=2026-04-30`,
    );
    const classes = serve(json({ ok: true, data: { items: [{ a: 1 }] } }));
    expect(await reports.cashClasses()).toEqual([{ a: 1 }]);
    expect(classes()[0]).toBe(`${BASE}/reads/reporting/list_cash_classes`);
  });

  it("sets a class with the caller's key", async () => {
    const call = serve(
      json({
        ok: true,
        receipt: { state: "SUCCEEDED", result: {} },
        effects: [],
      }),
    );
    const input = { account_id: "a", cash_class: "INVESTING" } as const;
    await reports.setCashClass(input, "key-1");
    expect(call()[0]).toBe(`${BASE}/commands/reporting.cash_flow.classify`);
    expect(JSON.parse(call()[1].body as string)).toMatchObject({
      idempotency_key: "key-1",
      payload: input,
    });
  });

  it("downloads a report under the server's file name", async () => {
    const call = serve(
      new Response("%PDF-", {
        status: 200,
        headers: {
          "content-type": "application/pdf",
          "content-disposition": 'attachment; filename="balance-sheet.pdf"',
        },
      }),
    );
    const file = await reports.file(
      { report: "balance_sheet", as_of: "2026-04-30" },
      "pdf",
    );
    expect(file.file_name).toBe("balance-sheet.pdf");
    expect(file.content_type).toBe("application/pdf");
    expect(await file.blob.text()).toBe("%PDF-");
    expect(call()[0]).toBe(
      `${BASE}/reads/reporting/export?report=balance_sheet&as_of=2026-04-30&format=pdf`,
    );
  });
});
