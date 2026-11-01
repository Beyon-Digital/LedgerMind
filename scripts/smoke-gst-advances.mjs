// Synthetic advance evidence only. Run on an isolated runtime and a fresh month.
// Credentials are supplied in memory and never printed.
import assert from "node:assert/strict";
import crypto from "node:crypto";
export async function checkGstAdvances(origin, headers, period = "2026-05") {
  async function request(path, method = "GET", body, status = 200) {
    const response = await fetch(new URL(path, origin), {
      method,
      headers: { ...headers, "content-type": "application/json" },
      body: body === undefined ? undefined : JSON.stringify(body),
      signal: AbortSignal.timeout(30000),
    });
    const result = await response.json();
    assert.equal(response.status, status, `${path}: ${JSON.stringify(result)}`);
    return result;
  }
  const path = `/api/v2/finance/reads/tax/gst-draft?period=${period}`;
  const savePath = "/api/v2/finance/commands/tax.gst.draft.save";
  const save = (payload, key, status = 200) =>
    request(
      savePath,
      "POST",
      { idempotency_key: `gst-advances-${period}-${key}`, payload },
      status,
    );
  assert.equal(
    (await request(path)).data.draft,
    null,
    "Use a fresh isolated draft month",
  );
  const baseline = {
    period,
    expected_version: 0,
    business_name: "Advance fixture only",
    gstin: "06AAACM5586C1ZL",
    registration_confirmed: true,
    sales_complete: false,
    records: [],
  };
  const first = await save(baseline, "baseline");
  assert.equal(first.receipt.state, "SUCCEEDED");
  assert.deepEqual(first.effects, []);
  const replay = await save({ ...baseline, advances: [] }, "baseline");
  assert.equal(replay.replayed, true);
  assert.deepEqual(replay.receipt, first.receipt);
  const canonical = (value) =>
    value === null || typeof value !== "object"
      ? value
      : Array.isArray(value)
        ? value.map(canonical)
        : Object.fromEntries(
            Object.keys(value)
              .filter((key) => value[key] !== null)
              .sort()
              .map((key) => [key, canonical(value[key])]),
          );
  const baseDraft = (await request(path)).data.draft;
  assert.equal(baseDraft.source_snapshot.advances, undefined);
  assert.equal(
    crypto
      .createHash("sha256")
      .update(JSON.stringify(canonical(baseDraft.source_snapshot)))
      .digest("hex"),
    baseDraft.snapshot_digest,
  );
  const unknown = {
    source_ref: "fixture:advance-confirmation",
    currency: "",
    registration_status: "PENDING",
    supply_kind: "UNKNOWN",
    disposition: "OUTSTANDING",
    reviewed: false,
  };
  const pending = { ...baseline, expected_version: 1, advances: [unknown] };
  await save(pending, "pending");
  const second = (await request(path)).data.draft;
  assert.equal(second.version, 2);
  assert.equal(second.input.advances[0].currency, "");
  assert.equal(second.summary.advance_review.needs_review, 1);
  assert.equal(second.summary.advance_review.included, 0);
  assert.equal(second.summary.ready_to_file, false);
  const service = {
    ...unknown,
    currency: "INR",
    receipt_voucher_number: "",
    payment_date: `${period}-03`,
    counterparty: "Fixture client",
    place_of_supply: "27",
    supply_kind: "SERVICES",
    gross_amount: "118.0000",
    taxable_amount: "100.0000",
    cgst: "0.0000",
    sgst: "0.0000",
    igst: "18.0000",
    cess: "0.0000",
    tax_rate: "18",
    domestic_taxable_confirmed: true,
    reviewed: true,
  };
  const active = {
    ...baseline,
    sales_complete: true,
    expected_version: 2,
    advances: [service],
  };
  await save(active, "services");
  const third = (await request(path)).data.draft;
  assert.equal(third.version, 3);
  assert.equal(third.summary.advance_review.included, 1);
  assert.equal(third.summary.liability_before_credit.igst, "18.0000");
  assert.ok(
    third.summary.sections.gstr1.some(
      (s) => s.code === "11A-ADV" && s.totals.taxable_amount === "100.0000",
    ),
  );
  assert.ok(
    third.summary.sections.gstr3b.some(
      (s) => s.code === "3.1(a)" && s.totals.igst === "18.0000",
    ),
  );
  assert.ok(
    third.summary.advance_review.rows[0].documentation_issues.length > 0,
  );
  assert.equal(third.summary.offline_export.files.length, 0);
  assert.ok(
    third.summary.offline_export.blocked.some((r) =>
      r.reason.includes("Table 11A"),
    ),
  );
  await save(
    {
      ...active,
      expected_version: 3,
      advances: [{ ...service, gross_amount: "118.0001", igst: "18.0001" }],
    },
    "wrong-tax",
    400,
  );
  assert.equal((await request(path)).data.draft.version, 3);
  await save(
    {
      ...active,
      expected_version: 3,
      advances: [
        {
          ...service,
          disposition: "SAME_PERIOD_INVOICE",
          linked_invoice_source_ref: "fixture:missing",
        },
      ],
    },
    "missing-invoice",
    400,
  );
  assert.equal((await request(path)).data.draft.version, 3);
  const invoice = {
    source_ref: "fixture:advance-invoice",
    invoice_number: "INV-001",
    document_date: `${period}-04`,
    counterparty: "Fixture client",
    kind: "SALE",
    currency: "INR",
    taxable_amount: "200.0000",
    cgst: "0.0000",
    sgst: "0.0000",
    igst: "36.0000",
    cess: "0.0000",
    reviewed: true,
    place_of_supply: "27",
    outward_treatment: "DOMESTIC_TAXABLE",
    invoice_value: "236.0000",
    tax_rate: "18",
  };
  await save(
    {
      ...active,
      expected_version: 3,
      records: [invoice],
      advances: [
        {
          ...service,
          disposition: "SAME_PERIOD_INVOICE",
          linked_invoice_source_ref: invoice.source_ref,
        },
      ],
    },
    "invoice-linked",
  );
  const fourth = (await request(path)).data.draft;
  assert.equal(fourth.version, 4);
  assert.equal(fourth.summary.advance_review.linked_invoices, 1);
  assert.equal(fourth.summary.advance_review.included, 0);
  assert.equal(fourth.summary.liability_before_credit.igst, "36.0000");
  assert.ok(
    fourth.summary.offline_export.files.some((f) => f.filename === "b2cs.csv"),
  );
  const historical = (await request(path + "&version=3")).data.draft;
  assert.equal(historical.snapshot_digest, third.snapshot_digest);
  assert.equal(historical.summary.liability_before_credit.igst, "18.0000");
  const noAuth = await fetch(new URL(path, origin));
  assert.equal(noAuth.status, 401);
  return {
    checks: 10,
    revision: 4,
    unknown_preserved: true,
    service_advance: true,
    pending_gstin_no_deferral: true,
    missing_voucher_no_deferral: true,
    invoice_not_double_counted: true,
    old_retry_stable: true,
    filing: false,
  };
}
