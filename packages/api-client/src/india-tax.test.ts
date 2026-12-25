import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { configureClientEnvironment, resetClientEnvironment } from "./env";
import {
  exportFileName,
  exportProblems,
  hasWithholdingProblem,
  indiaTaxApi,
} from "./india-tax";

const fetcher = vi.fn();

function sent(call = 0) {
  const [url, init] = fetcher.mock.calls[call] as [string, RequestInit];
  return {
    path: url.replace("https://ledger.example/api/v2/finance", ""),
    method: init.method ?? "GET",
    body: init.body ? JSON.parse(init.body as string) : null,
  };
}

function answers(data: unknown) {
  fetcher.mockResolvedValue(Response.json({ ok: true, data }));
}

function succeeds(result: unknown) {
  fetcher.mockResolvedValue(
    Response.json({
      state: "SUCCEEDED",
      receipt: { state: "SUCCEEDED", result },
    }),
  );
}

beforeEach(() => {
  fetcher.mockReset();
  configureClientEnvironment({
    apiBaseUrl: "https://ledger.example",
    getTenantId: () => "tenant-a",
    getAccessToken: () => "access",
    fetchImpl: fetcher,
  });
});
afterEach(resetClientEnvironment);

describe("codes", () => {
  it("searches with only the filters given", async () => {
    answers({ matches: [], dictionary_version: "1", headings_complete: false });
    const found = await indiaTaxApi.searchHsn({ q: "laptop & bag" });
    expect(sent().path).toBe("/reads/tax/hsn-search?q=laptop+%26+bag");
    expect(found.headings_complete).toBe(false);
  });

  it("binds a classification to the version the person saw", async () => {
    succeeds({ row_version: 4 });
    const input = {
      catalog_item_id: "item",
      expected_version: 3,
      hsn_sac: "998314",
      tax_category: "gst-18",
    };
    const done = await indiaTaxApi.classifyItem(input, "key-1");
    expect(sent().path).toBe("/commands/commercial.catalog.classify");
    expect(sent().body).toEqual({ idempotency_key: "key-1", payload: input });
    expect(done.row_version).toBe(4);
  });
});

describe("withholding", () => {
  it("asks for one party, section and financial year", async () => {
    answers({ base: "1000.0000" });
    await indiaTaxApi.withholdingYear({
      party_id: "p",
      section: "S1",
      fy: "2026-27",
    });
    expect(sent().path).toBe(
      "/reads/tax/withholding-ytd?party_id=p&section=S1&fy=2026-27",
    );
  });

  it("gives null for a document that withheld nothing", async () => {
    answers({ header_id: "h", withholding: null });
    await expect(indiaTaxApi.documentWithholding("h")).resolves.toBeNull();
  });

  it("tells a section that cannot be used from one that can", () => {
    expect(hasWithholdingProblem(null)).toBe(false);
    expect(
      hasWithholdingProblem({ section: null, none_reason: "Goods only" }),
    ).toBe(false);
    expect(
      hasWithholdingProblem({
        section: "S9",
        problem: "withholding_section_not_in_force:S9:2026-06-15",
      }),
    ).toBe(true);
  });
});

describe("files for the portals", () => {
  it("keeps the file as text, so its numbers stay exact", async () => {
    const payload = '{"TotInvVal":9007199254740993.10}';
    answers({ header_id: "h", schema_version: "1.1", payload, issues: [] });
    const file = await indiaTaxApi.eInvoice("h");
    expect(sent().path).toBe("/reads/tax/einvoice?header_id=h");
    expect(file.payload).toBe(payload);
  });

  it("sends the documents and the transport in the body", async () => {
    answers({ payload: null, refused: [], consignments: [] });
    const transport = {
      mode: "ROAD",
      distance_km: 90,
      vehicle_no: "MH01AB1234",
    } as const;
    await indiaTaxApi.eWayBill(["a", "b"], transport);
    expect(sent()).toEqual({
      path: "/reads/tax/ewaybill",
      method: "POST",
      body: { header_ids: ["a", "b"], transport },
    });
  });

  it("names the document of a problem only when there are several", () => {
    const issues = [{ code: "uqc", line: 1, message: "Line 1 has no unit." }];
    expect(exportProblems([{ number: "INV-1", issues }])).toEqual([
      "Line 1 has no unit.",
    ]);
    expect(
      exportProblems([
        { number: "INV-1", issues },
        { number: "", issues: [{ code: "vehicle", message: "No vehicle." }] },
      ]),
    ).toEqual(["INV-1: Line 1 has no unit.", "No vehicle."]);
  });

  it("makes a file name that every system accepts", () => {
    expect(exportFileName("einvoice", "INV/2026-1")).toBe(
      "einvoice-INV-2026-1.json",
    );
    expect(exportFileName("ewaybill", "//")).toBe("ewaybill.json");
  });
});
