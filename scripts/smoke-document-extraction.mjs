// Synthetic fixtures only. Call after rebuilding/restarting an isolated runtime.
// Credentials are supplied in memory and never printed.
import assert from "node:assert/strict";
import fs from "node:fs/promises";

export async function checkDocumentExtraction(origin, headers, fixtures) {
  async function upload(path, type) {
    const response = await fetch(new URL("/api/v1/media", origin), {
      method: "POST",
      headers: {
        ...headers,
        "content-type": type,
        "x-filename": path.split("/").at(-1),
      },
      body: await fs.readFile(path),
    });
    const data = await response.json();
    assert.equal(response.status, 200, JSON.stringify(data));
    return data.object.id;
  }
  async function extract(id) {
    const response = await fetch(
      new URL(`/api/v1/media/${id}/extract`, origin),
      {
        method: "POST",
        headers,
        signal: AbortSignal.timeout(180000),
      },
    );
    const data = await response.json();
    assert.equal(response.status, 200, JSON.stringify(data));
    return data.extraction;
  }
  const scanId = await upload(fixtures.scanPath, "application/pdf");
  const scan = await extract(scanId);
  assert.equal(scan.engine, "pdf-extract+ocrs");
  assert.equal(scan.pages[0].page, 1);
  assert.equal(scan.pages[0].method, "ocr");
  assert.match(scan.text, /1000\.00/);
  const cached = await extract(scanId);
  assert.equal(cached.cached, true);
  assert.equal(cached.text, scan.text);
  const xlsxId = await upload(
    fixtures.xlsxPath,
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
  );
  const sheet = await extract(xlsxId);
  assert.equal(sheet.engine, "xlsx-lexical-v1");
  assert.match(sheet.text, /B1\t9007199254740993\.1250/);
  assert.match(sheet.text, /unverified cached value/);
  if (fixtures.docxPath) {
    const docxId = await upload(
      fixtures.docxPath,
      "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    );
    const docx = await extract(docxId);
    assert.equal(docx.engine, "docx-text-v1");
    assert.match(docx.text, /TEST-DOCX-001/);
    assert.match(docx.text, /9007199254740993\.1250/);
  }
  const suggestUrl = new URL(`/api/v1/media/${xlsxId}/suggest-fields`, origin);
  const rejected = await fetch(suggestUrl, {
    method: "POST",
    headers: { ...headers, "content-type": "application/json" },
    body: JSON.stringify({ allow_cloud: false }),
  });
  assert.equal(rejected.status, 400);
  const noAuth = await fetch(suggestUrl, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ allow_cloud: true }),
  });
  assert.equal(noAuth.status, 401);
  if (fixtures.expectCloudUnavailable) {
    const unconfigured = await fetch(suggestUrl, {
      method: "POST",
      headers: { ...headers, "content-type": "application/json" },
      body: JSON.stringify({ allow_cloud: true }),
    });
    assert.equal(unconfigured.status, 503);
    assert.equal(
      (await unconfigured.json()).error.code,
      "CLOUD_EXTRACTION_UNAVAILABLE",
    );
  }
  return {
    docx: Boolean(fixtures.docxPath),
    scanned_pdf: true,
    exact_xlsx: true,
    cached: true,
    cloud_opt_in_required: true,
    auth: true,
  };
}
