import { afterEach, describe, expect, it, vi } from "vitest";

import { configureClientEnvironment, resetClientEnvironment } from "./env";
import { taxV2Api } from "./tax-v2";

function response(body: unknown): Response {
  return new Response(JSON.stringify(body), {
    headers: { "content-type": "application/json" },
  });
}

afterEach(resetClientEnvironment);

describe("canonical tax client", () => {
  it("unwraps profiles and sends the currently selected tenant with explicit entity scope", async () => {
    let tenant = "tenant-a";
    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce(
        response({
          ok: true,
          data: { profile: { entity_id: "entity-a", version: 1 } },
        }),
      )
      .mockResolvedValueOnce(response({ ok: true, data: { profile: null } }));
    configureClientEnvironment({
      apiBaseUrl: "http://test.local",
      getAccessToken: () => "token",
      getTenantId: () => tenant,
      fetchImpl: fetchMock as unknown as typeof fetch,
    });
    expect(
      await taxV2Api.profile({ headers: { "x-entity-id": "entity-a" } }),
    ).toMatchObject({ version: 1 });
    tenant = "tenant-b";
    expect(
      await taxV2Api.profile({ headers: { "x-entity-id": "entity-b" } }),
    ).toBeNull();
    const first = new Headers(fetchMock.mock.calls[0]?.[1].headers);
    const second = new Headers(fetchMock.mock.calls[1]?.[1].headers);
    expect(first.get("x-tenant-id")).toBe("tenant-a");
    expect(first.get("x-entity-id")).toBe("entity-a");
    expect(second.get("x-tenant-id")).toBe("tenant-b");
    expect(second.get("x-entity-id")).toBe("entity-b");
  });

  it("preserves exact monetary strings and pins the revision in preview requests", async () => {
    const fetchMock = vi
      .fn()
      .mockResolvedValue(response({ ok: true, data: { status: "DRAFT" } }));
    configureClientEnvironment({
      apiBaseUrl: "http://test.local",
      getAccessToken: () => "t",
      getTenantId: () => "tenant-a",
      fetchImpl: fetchMock as unknown as typeof fetch,
    });
    const amount = "12345678901234567890123.4567";
    await taxV2Api.preview({
      profile_version: 7,
      code: "EXAMPLE+SPLIT",
      amount,
      document_date: "2026-06-01",
    });
    const url = new URL(fetchMock.mock.calls[0]?.[0] as string);
    expect(url.pathname).toBe("/api/v2/finance/reads/tax/preview");
    expect(url.searchParams.get("amount")).toBe(amount);
    expect(url.searchParams.get("code")).toBe("EXAMPLE+SPLIT");
    expect(url.searchParams.get("profile_version")).toBe("7");
  });

  it("reads the tax report with its range and filters and keeps every amount a string", async () => {
    const report = {
      start: "2026-04-01",
      end: "2026-04-30",
      rows: [
        {
          tax_code: "GST18",
          jurisdiction: "IN",
          taxable_base: "-12345678901234567890123.4567",
          tax_collected: "-2222222222222222222222.2222",
          tax_paid: "0.0000",
          net_payable: "-2222222222222222222222.2222",
        },
      ],
      total_collected: "-2222222222222222222222.2222",
      total_paid: "0.0000",
      total_net_payable: "-2222222222222222222222.2222",
    };
    const fetchMock = vi
      .fn()
      .mockImplementation(async () => response({ ok: true, data: report }));
    configureClientEnvironment({
      apiBaseUrl: "http://test.local",
      getAccessToken: () => "t",
      getTenantId: () => "tenant-a",
      fetchImpl: fetchMock as unknown as typeof fetch,
    });
    const result = await taxV2Api.taxReport({
      start: "2026-04-01",
      end: "2026-04-30",
      registration_id: "5b1c1f1e-5a53-4b7c-9d3b-0d2b3c1a2b3c",
      jurisdiction: "US-CA",
    });
    expect(result).toEqual(report);
    expect(typeof result.rows[0]?.tax_collected).toBe("string");
    const url = new URL(fetchMock.mock.calls[0]?.[0] as string);
    expect(url.pathname).toBe("/api/v2/finance/reads/tax/report");
    expect(url.searchParams.get("start")).toBe("2026-04-01");
    expect(url.searchParams.get("end")).toBe("2026-04-30");
    expect(url.searchParams.get("registration_id")).toBe(
      "5b1c1f1e-5a53-4b7c-9d3b-0d2b3c1a2b3c",
    );
    expect(url.searchParams.get("jurisdiction")).toBe("US-CA");

    await taxV2Api.taxReport({ start: "2026-04-01", end: "2026-04-30" });
    const bare = new URL(fetchMock.mock.calls[1]?.[0] as string);
    expect(bare.searchParams.has("registration_id")).toBe(false);
    expect(bare.searchParams.has("jurisdiction")).toBe(false);
  });

  it("reads a draft's tax settlement beside its exact figures", async () => {
    const preview = {
      header_id: "7f3f2f27-86c4-4a0a-8b0e-0b6f8e4f6a11",
      tax: {
        engaged: true,
        tax_date: "2026-06-15",
        tax_date_source: "draft",
        place_of_supply_override: null,
      },
      lines: [
        {
          line_key: "9c2d9a1f-7c1e-4b5a-9b57-5b0f6f4d2c01",
          extended: "1000.0000",
          line_discount: "0.0000",
          doc_discount_share: "0.0000",
          tax_base: "1000.0000",
          net: "1000.0000",
          tax: "180.0000",
          gross: "1180.0000",
          tax_code: "GST18",
          components: [
            {
              name: "CGST",
              rate: "9",
              account_number: "2110",
              tax_amount: "90.0000",
            },
            {
              name: "SGST",
              rate: "9",
              account_number: "2120",
              tax_amount: "90.0000",
            },
          ],
          tax_source: "DETERMINED",
          determined_tax_code: "GST18",
          tax_reason: null,
          outcome: "determined",
          outcome_reason: null,
          place_of_supply: { country: "IN", region: "27", source: "gstin" },
          supply: "intra_state",
          jurisdiction: "IN",
          unknown: [],
          candidates: [
            {
              code: "GST18",
              name: "GST 18%",
              jurisdiction: "IN",
              components: [
                { name: "CGST", rate: "9" },
                { name: "SGST", rate: "9" },
              ],
            },
          ],
          other_codes: [{ code: "GST5", name: "GST 5%" }],
          stale: false,
        },
      ],
      extended_total: "1000.0000",
      discount_total: "0.0000",
      net_total: "1000.0000",
      tax_total: "180.0000",
      gross_total: "1180.0000",
      residual_net: "0.0000",
    };
    const fetchMock = vi
      .fn()
      .mockImplementation(async () => response({ ok: true, data: preview }));
    configureClientEnvironment({
      apiBaseUrl: "http://test.local",
      getAccessToken: () => "t",
      getTenantId: () => "tenant-a",
      fetchImpl: fetchMock as unknown as typeof fetch,
    });
    const result = await taxV2Api.draftTaxPreview(preview.header_id);
    expect(result).toEqual(preview);
    expect(result.lines[0]?.tax_source).toBe("DETERMINED");
    expect(typeof result.lines[0]?.tax).toBe("string");
    const url = new URL(fetchMock.mock.calls[0]?.[0] as string);
    expect(url.pathname).toBe(
      "/api/v2/finance/reads/commercial/preview_totals",
    );
    expect(url.searchParams.get("header_id")).toBe(preview.header_id);
  });

  it("retries profile saves with the same body and idempotency key after a disconnect", async () => {
    const fetchMock = vi
      .fn()
      .mockRejectedValueOnce(new TypeError("connection reset"))
      .mockResolvedValueOnce(
        response({ receipt: { operation: "tax.profile.save" }, effects: [] }),
      );
    configureClientEnvironment({
      apiBaseUrl: "http://test.local",
      getAccessToken: () => "t",
      getTenantId: () => "tenant-a",
      fetchImpl: fetchMock as unknown as typeof fetch,
    });
    const payload = {
      country: "IN",
      entity_kind: "PERSONAL" as const,
      period_start: "2026-04-01",
      period_end: "2027-03-31",
      expected_version: 0,
    };
    await taxV2Api.saveProfile(payload, "tax-draft-same-key", {
      headers: { "x-entity-id": "entity-a" },
    });
    expect(fetchMock).toHaveBeenCalledTimes(2);
    for (const [url, init] of fetchMock.mock.calls as [string, RequestInit][]) {
      expect(url).toBe(
        "http://test.local/api/v2/finance/commands/tax.profile.save",
      );
      expect(JSON.parse(init.body as string)).toEqual({
        idempotency_key: "tax-draft-same-key",
        payload,
      });
      expect(new Headers(init.headers).get("x-entity-id")).toBe("entity-a");
    }
  });
});
