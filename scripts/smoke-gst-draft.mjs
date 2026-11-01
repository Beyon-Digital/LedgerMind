// Run against an isolated local runtime. Never receives or prints credentials.
import assert from "node:assert/strict";
export async function checkGstDraft(origin, headers, period = "2026-10") {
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
  const base = `/api/v2/finance/reads/tax/gst-draft?period=${period}`;
  const existing = await request(base);
  assert.equal(
    existing.data.draft,
    null,
    "Use a fresh isolated data directory",
  );
  const payload = {
    period,
    expected_version: 0,
    business_name: "GST smoke fixture",
    records: [
      {
        source_ref: "fixture:invoice",
        invoice_number: "SMOKE1",
        counterparty: "Fixture only",
        document_date: `${period}-02`,
        kind: "PURCHASE",
        currency: "INR",
        reverse_charge: false,
        taxable_amount: "100.1250",
        cgst: "0.0000",
        sgst: "0.0000",
        igst: "18.0225",
        cess: "0.0000",
        reviewed: true,
      },
    ],
  };
  const key = `gst-smoke-${period}-r1`;
  const path = "/api/v2/finance/commands/tax.gst.draft.save";
  const saved = await request(path, "POST", { idempotency_key: key, payload });
  assert.equal(saved.receipt.state, "SUCCEEDED");
  const replay = await request(path, "POST", { idempotency_key: key, payload });
  assert.deepEqual(
    replay.receipt,
    saved.receipt,
    "Retry must replay the exact receipt",
  );
  assert.deepEqual(replay.effects, saved.effects);
  assert.equal(replay.replayed, true);
  const read = await request(base);
  assert.equal(read.data.draft.version, 1);
  assert.equal(read.data.draft.summary.purchases.igst, "18.0225");
  assert.equal(read.data.draft.summary.ready_to_file, false);
  assert.equal(read.data.draft.summary.credit_eligible, null);
  await request(
    path,
    "POST",
    { idempotency_key: `gst-smoke-${period}-stale`, payload },
    409,
  );
  const next = structuredClone(payload);
  next.expected_version = 1;
  next.records[0].reviewed = false;
  await request(path, "POST", {
    idempotency_key: `gst-smoke-${period}-r2`,
    payload: next,
  });
  assert.equal(
    (await request(base)).data.draft.summary.purchases.igst,
    "0.0000",
  );
  assert.equal(
    (await request(`${base}&version=1`)).data.draft.summary.purchases.igst,
    "18.0225",
  );
  const noAuth = await fetch(new URL(base, origin));
  assert.equal(noAuth.status, 401);
  const tools = await request("/mcp", "POST", {
    jsonrpc: "2.0",
    id: 1,
    method: "tools/list",
  });
  assert.ok(tools.result.tools.some((t) => t.name === "get_gst_draft"));
  const draftTool = await request("/mcp", "POST", {
    jsonrpc: "2.0",
    id: 2,
    method: "tools/call",
    params: { name: "get_gst_draft", arguments: { period } },
  });
  assert.equal(draftTool.result.isError, false);
  const gmail = await request("/api/v1/local/gmail/status");
  assert.equal(gmail.scope, "gmail.readonly");
  return { checks: 12, draft_revision: 2, mcp: true, filing: false };
}
