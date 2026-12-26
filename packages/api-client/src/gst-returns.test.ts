import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { configureClientEnvironment, resetClientEnvironment } from "./env";
import {
  GST_NOT_READY,
  gstNotReadyWords,
  gstReturnsApi,
  isGstReturnPrepared,
  type GstReturnDetail,
  type GstReturnRef,
} from "./gst-returns";

const fetcher = vi.fn();
const june: GstReturnRef = {
  registration_id: "reg-1",
  form: "GSTR3B",
  period_start: "2026-06",
  period_months: 1,
};

function sent(call = 0) {
  const [url, init] = fetcher.mock.calls[call] as [string, RequestInit];
  return {
    path: url.replace("https://ledger.example/api/v2/finance", ""),
    method: init.method ?? "GET",
    body: init.body ? JSON.parse(init.body as string) : null,
  };
}

function answers(data: unknown) {
  fetcher.mockImplementation(async () => Response.json({ ok: true, data }));
}

function succeeds(result: unknown) {
  fetcher.mockImplementation(async () =>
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

describe("reads", () => {
  it("asks for the calendar with only the filters given", async () => {
    answers({ today: "2026-07-05", registrations: [] });
    await gstReturnsApi.calendar();
    await gstReturnsApi.calendar({ from: "2026-06-01", to: undefined });
    expect(sent(0).path).toBe("/reads/tax/calendar");
    expect(sent(1).path).toBe("/reads/tax/calendar?from=2026-06-01");
  });

  it("names the registration, form and period of every return", async () => {
    answers({ version: null });
    const query =
      "registration_id=reg-1&form=GSTR3B&period_start=2026-06&period_months=1";
    await gstReturnsApi.preview({ ...june, limit: 50 });
    await gstReturnsApi.detail({ ...june, version: 2 });
    await gstReturnsApi.exportFiles({ ...june, format: "worksheet" });
    expect(sent(0).path).toBe(`/reads/tax/return-preview?${query}&limit=50`);
    expect(sent(1).path).toBe(`/reads/tax/return?${query}&version=2`);
    expect(sent(2).path).toBe(
      `/reads/tax/return-export?${query}&format=worksheet`,
    );
  });

  it("asks for the statement of one month and the tax of one period", async () => {
    answers({ rows: [] });
    await gstReturnsApi.gstr2b({ registration_id: "reg-1", period: "2026-06" });
    await gstReturnsApi.liability({
      registration_id: "reg-1",
      period_start: "2026-04",
      period_months: 3,
    });
    expect(sent(0).path).toBe(
      "/reads/tax/gstr2b?registration_id=reg-1&period=2026-06",
    );
    expect(sent(1).path).toBe(
      "/reads/tax/liability?registration_id=reg-1&period_start=2026-04&period_months=3",
    );
  });

  it("keeps money as the text the server sent", async () => {
    const heads = { igst: "0.0000", cgst: "0.0000", sgst: "100000000000.0001" };
    answers({ version: 1, liability: { cash: heads } });
    const found = await gstReturnsApi.liability(june);
    expect(found.liability?.cash.sgst).toBe("100000000000.0001");
  });
});

describe("commands", () => {
  it("sends each to its own operation with the caller's key", async () => {
    succeeds({ version: 1 });
    const heads = { igst: "0", cgst: "90", sgst: "90" };
    const period = {
      registration_id: "reg-1",
      period_start: "2026-06",
      period_months: 1,
    } as const;
    const filing = {
      ...june,
      version: 1,
      payload_digest: "d",
      arn: "AA270626000001Z",
      filed_on: "2026-07-11",
      evidence_ids: ["e"],
    };
    const payment = {
      ...period,
      payment_date: "2026-07-20",
      cash_account_id: "bank",
      evidence_ids: ["e"],
      cash_paid: heads,
    };
    const calls: Array<[string, object, Promise<unknown>]> = [];
    const add = <T extends object>(
      operation: string,
      input: T,
      call: (input: T, key: string) => Promise<unknown>,
    ) => calls.push([operation, input, call(input, `key-${calls.length}`)]);
    add(
      "tax.filing.preferences.save",
      {
        registration_id: "reg-1",
        expected_version: 0,
        frequency: "QUARTERLY" as const,
        effective_from: "2026-04",
      },
      gstReturnsApi.savePreferences,
    );
    add(
      "tax.return.prepare",
      { ...june, expected_version: 0 },
      gstReturnsApi.prepare,
    );
    add(
      "tax.gst.gstr2b.import",
      {
        registration_id: "reg-1",
        period: "2026-06",
        evidence_id: "e",
        expected_version: 0,
      },
      gstReturnsApi.importGstr2b,
    );
    add(
      "tax.registration.assign_series",
      { series_id: "s", registration_id: null },
      gstReturnsApi.assignSeries,
    );
    add("tax.return.mark_filed", filing, gstReturnsApi.markFiled);
    add("tax.return.settle", payment, gstReturnsApi.settle);
    add(
      "tax.return.settlement.reverse",
      {
        ...period,
        settlement_id: "s",
        reversal_date: "2026-07-21",
        reason: "Wrong amount",
      },
      gstReturnsApi.reverseSettlement,
    );
    await Promise.all(calls.map(([, , done]) => done));
    calls.forEach(([operation, input], i) => {
      expect(sent(i)).toEqual({
        path: `/commands/${operation}`,
        method: "POST",
        body: { idempotency_key: `key-${i}`, payload: input },
      });
    });
  });

  it("names the registration that becomes the default", async () => {
    succeeds({ registration_id: "reg-2", is_default: true });
    await gstReturnsApi.setDefaultRegistration("reg-2", "key");
    expect(sent()).toEqual({
      path: "/commands/tax.registration.set_default",
      method: "POST",
      body: { idempotency_key: "key", payload: { registration_id: "reg-2" } },
    });
  });

  it("sends only what a review changes, and a null to take it back", async () => {
    succeeds({ version: 3, changed: ["opening_credit", "supplier_refs"] });
    const changes = {
      sales_complete: true,
      opening_credit: null,
      supplier_refs: { doc: { number: "S/1", date: "2026-06-15" }, old: null },
    };
    const done = await gstReturnsApi.review(
      {
        registration_id: "reg-1",
        period_start: "2026-06",
        period_months: 1,
        expected_version: 2,
        changes,
      },
      "key",
    );
    expect(sent().body.payload.changes).toEqual(changes);
    expect(done.version).toBe(3);
  });
});

describe("words", () => {
  it("says what stands in the way and never hides an unknown reason", () => {
    expect(gstNotReadyWords(["stale", "something_new"])).toEqual([
      GST_NOT_READY.stale,
      "something_new",
    ]);
  });

  it("tells a prepared return from one that is not", () => {
    const none = { version: null } as GstReturnDetail;
    const some = { version: { version: 1 } } as GstReturnDetail;
    expect([none, some].map(isGstReturnPrepared)).toEqual([false, true]);
  });
});
