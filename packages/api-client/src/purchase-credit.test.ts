import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

import { afterEach, describe, expect, it, vi } from "vitest";

import { configureClientEnvironment, resetClientEnvironment } from "./env";
import type { LineInputCredit } from "./india-tax";
import { creditWhyWords, purchaseCredit } from "./purchase-credit";

const READS = "http://test.local/api/v2/finance/reads";

function serve(data: unknown) {
  const mock = vi.fn().mockImplementation(async () => {
    return new Response(JSON.stringify({ ok: true, data }), {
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
  return () => {
    const [url, init] = mock.mock.calls.at(-1) as [string, RequestInit];
    return {
      url: url.replace(READS, ""),
      method: init.method,
      body: init.body ? JSON.parse(init.body as string) : undefined,
    };
  };
}

afterEach(resetClientEnvironment);

describe("purchase credit client", () => {
  it("previews an expense and a bank line in a body", async () => {
    const sent = serve({ makes: "BILL", claimed: "180.0000" });
    const itc_override = {
      outcome: "ELIGIBLE",
      reason: "Used to teach driving",
    } as const;
    const expense = {
      expense_date: "2026-06-15",
      currency: "INR",
      amount: "1180.0000",
      vendor_party_id: "v",
      tax_code: "GST18",
      hsn_sac: "8703",
      itc_override,
    };
    expect(await purchaseCredit.previewExpense(expense)).toEqual({
      makes: "BILL",
      claimed: "180.0000",
    });
    expect(sent()).toEqual({
      url: "/purchases/preview_expense",
      method: "POST",
      body: expense,
    });
    await purchaseCredit.previewLine({ bank_line_id: "l", hsn_sac: "998314" });
    expect(sent()).toMatchObject({
      url: "/banking/preview_line",
      body: { bank_line_id: "l", hsn_sac: "998314" },
    });
    const line = {
      party_id: "p",
      report_date: "2026-06-15",
      currency: "INR",
      amount: "1180.0000",
      tax_code: "GST18",
      hsn_sac: "996411",
    };
    await purchaseCredit.previewClaimLine(line);
    expect(sent()).toEqual({
      url: "/expenses/preview_claim_line",
      method: "POST",
      body: line,
    });
  });

  it("reads an issued bill's credit and an advance's tax", async () => {
    const sent = serve({});
    await purchaseCredit.issued("h-1");
    expect(sent().url).toBe("/commercial/issued_input_credit?header_id=h-1");
    await purchaseCredit.previewVendorAdvance({
      party_id: "p",
      section: "S2",
      currency: "INR",
      amount: "900.0000",
      accounting_date: "2026-06-15",
    });
    expect(sent().url).toBe(
      "/payments/preview_vendor_advance?party_id=p&section=S2&currency=INR&amount=900.0000&accounting_date=2026-06-15",
    );
  });

  it("says the outcome, not only who decided it", () => {
    const credit = (eligibility: LineInputCredit["eligibility"]) =>
      ({ eligibility }) as LineInputCredit;
    expect(creditWhyWords("STATED_BY_PERSON", credit("ELIGIBLE"))).toContain(
      "Claimed",
    );
    expect(creditWhyWords("STATED_BY_PERSON", credit("INELIGIBLE"))).toContain(
      "cost",
    );
    expect(creditWhyWords("UNDECIDED", credit("UNREVIEWED"))).toContain("cost");
    expect(creditWhyWords("UNDECIDED", credit("ELIGIBLE"))).toContain(
      "Claimed",
    );
  });

  it("knows every reason the server gives", () => {
    const source = readFileSync(
      fileURLToPath(
        new URL(
          "../../../apps/core/src/finance/commercial/documents/input_credit.rs",
          import.meta.url,
        ),
      ),
      "utf8",
    );
    const split = source.split("impl Split {")[1]!.split("\n}\n")[0]!;
    const given = [...split.matchAll(/=> "([A-Z_]+)"/g)].map((m) => m[1]!);
    expect(given.length).toBe(7);
    for (const why of given)
      expect(
        creditWhyWords(why as Parameters<typeof creditWhyWords>[0]),
      ).toBeTruthy();
  });
});
