// Run only against an isolated local runtime and a fresh month. Never prints credentials.
import assert from "node:assert/strict";
export async function checkGstEvidence(origin, headers, period = "2026-08") {
  async function request(path, method = "GET", body, expected = 200) {
    const response = await fetch(new URL(path, origin), {
      method,
      headers: { ...headers, "content-type": "application/json" },
      body: body === undefined ? undefined : JSON.stringify(body),
      signal: AbortSignal.timeout(30000),
    });
    const value = await response.json();
    assert.equal(
      response.status,
      expected,
      `${path}: ${JSON.stringify(value)}`,
    );
    return value;
  }
  const readPath = `/api/v2/finance/reads/tax/gst-draft?period=${period}`;
  assert.equal(
    (await request(readPath)).data.draft,
    null,
    "Use a fresh isolated draft month",
  );
  const conditions = Object.fromEntries(
    [
      "business_use",
      "goods_or_services_received",
      "valid_tax_document",
      "supplier_tax_paid",
      "return_furnished",
      "within_time_limit",
      "not_blocked",
      "payment_rule_satisfied",
    ].map((name) => [name, true]),
  );
  const purchase = {
    source_ref: "fixture:evidence/purchase",
    invoice_number: "PUR/1",
    document_date: `${period}-02`,
    counterparty: "Fixture supplier",
    counterparty_gstin: "27AAACM5586C1ZH",
    kind: "PURCHASE",
    currency: "INR",
    taxable_amount: "100.0000",
    cgst: "0.0000",
    sgst: "0.0000",
    igst: "18.0000",
    cess: "0.0000",
    reviewed: true,
    itc_eligibility: "ELIGIBLE",
    itc_conditions: conditions,
  };
  const sale = {
    ...purchase,
    source_ref: "fixture:evidence/sale",
    invoice_number: "SALE/1",
    counterparty: "Fixture customer",
    kind: "SALE",
    itc_eligibility: "UNREVIEWED",
    outward_treatment: "DOMESTIC_TAXABLE",
    place_of_supply: "27",
    taxable_amount: "200.0000",
    igst: "36.0000",
    invoice_value: "236.0000",
    tax_rate: "18",
  };
  const statement = {
    source_ref: "fixture:evidence/2b",
    period,
    gstin: "06AAACM5586C1ZL",
    complete: true,
    unsupported_tables: [],
    records: [
      {
        source_ref: "fixture:evidence/2b/1",
        supplier_gstin: purchase.counterparty_gstin,
        invoice_number: purchase.invoice_number,
        document_date: purchase.document_date,
        kind: purchase.kind,
        taxable_amount: purchase.taxable_amount,
        cgst: purchase.cgst,
        sgst: purchase.sgst,
        igst: purchase.igst,
        cess: purchase.cess,
        itc_available: true,
      },
    ],
  };
  const payload = {
    period,
    expected_version: 0,
    business_name: "GST evidence smoke fixture",
    gstin: statement.gstin,
    registration_confirmed: true,
    sales_complete: true,
    purchases_complete: true,
    records: [purchase, sale],
    gstr2b: statement,
  };
  const savePath = "/api/v2/finance/commands/tax.gst.draft.save";
  const saved = await request(savePath, "POST", {
    idempotency_key: `gst-evidence-${period}-v1`,
    payload,
  });
  assert.equal(saved.receipt.state, "SUCCEEDED");
  const first = (await request(readPath)).data.draft;
  assert.equal(first.version, 1);
  assert.equal(first.summary.reconciliation.matched, 1);
  assert.equal(first.summary.credit_eligible.igst, "18.0000");
  assert.equal(first.summary.liability_before_credit.igst, "36.0000");
  assert.equal(
    first.summary.net_tax_payable,
    null,
    "No naive statutory offset",
  );
  assert.equal(first.summary.filing_available, false);
  assert.equal(first.summary.sections.gstr1[0].code, "4-B2B");
  assert.equal(first.summary.offline_export.tool_version, "3.2.4");
  assert.equal(
    first.summary.offline_export.files[0].filename,
    "b2b,sez,de.csv",
  );
  assert.ok(first.summary.offline_export.files[0].csv.includes("SALE/1"));
  assert.ok(
    first.summary.offline_export.files[0].csv.includes(
      ",236.00,27-Maharashtra,",
    ),
  );
  const missingCondition = structuredClone(payload);
  missingCondition.records[0].itc_conditions.not_blocked = false;
  const preview = await request("/mcp", "POST", {
    jsonrpc: "2.0",
    id: 1,
    method: "tools/call",
    params: {
      name: "preview_gst_draft",
      arguments: { draft: missingCondition },
    },
  });
  assert.equal(preview.result.isError, false);
  const previewBody = JSON.parse(preview.result.content[0].text);
  assert.equal(previewBody.saved, false);
  assert.equal(previewBody.summary.credit_eligible, null);
  assert.equal(previewBody.summary.credit_candidate.igst, "0.0000");
  const mismatch = structuredClone(payload);
  mismatch.expected_version = 1;
  mismatch.gstr2b.records[0].igst = "18.0001";
  await request(savePath, "POST", {
    idempotency_key: `gst-evidence-${period}-v2`,
    payload: mismatch,
  });
  const second = (await request(readPath)).data.draft;
  assert.equal(second.version, 2);
  assert.equal(second.summary.reconciliation.mismatched, 1);
  assert.equal(second.summary.credit_eligible, null);
  const historic = (await request(`${readPath}&version=1`)).data.draft;
  assert.equal(historic.snapshot_digest, first.snapshot_digest);
  assert.equal(historic.summary.credit_eligible.igst, "18.0000");
  assert.equal((await fetch(new URL(readPath, origin))).status, 401);
  return {
    checks: 20,
    revision: 2,
    exact_match: true,
    conditional_credit: true,
    offline_csv: true,
    filing: false,
  };
}
