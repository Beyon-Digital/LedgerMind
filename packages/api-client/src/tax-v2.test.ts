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
