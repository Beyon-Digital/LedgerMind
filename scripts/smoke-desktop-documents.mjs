import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { setTimeout as delay } from 'node:timers/promises';

// Synthetic fixtures only. Exercise the production child process through the
// public media routes and the actual canonical worker; never call a provider.
export async function checkDocumentRuntime(origin, headers, previous) {
  async function request(path, options = {}, fixture = '') {
    const response = await fetch(new URL(path, origin), {
      ...options, headers: { ...headers, ...options.headers },
      signal: AbortSignal.timeout(115000),
    });
    const result = await response.json().catch(() => null);
    const code = result?.error?.code;
    const diagnostic = typeof code === 'string' && /^[A-Z0-9_]{1,80}$/.test(code) ? `; ${code}` : '';
    const context = fixture ? `${fixture}: ` : '';
    assert.ok(response.ok, `${context}${options.method || 'GET'} ${path} failed (${response.status}${diagnostic})`);
    assert.notEqual(result, null, `${context}${path} must return JSON`);
    return result;
  }
  async function command(op, key, payload) {
    const result = await request(`/api/v2/finance/commands/${op}`, {
      method: 'POST', headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ idempotency_key: key, payload }),
    });
    assert.equal(result.state, 'SUCCEEDED', `${op} must succeed`);
    return result.receipt.result;
  }
  async function status(jobId) {
    return (await request(`/api/v2/finance/reads/evidence/extraction_status?job_id=${jobId}`)).data;
  }
  if (previous) {
    const job = await status(previous.job_id);
    assert.equal(job.state, 'SUCCEEDED');
    assert.equal(job.run_id, previous.run_id, 'Extraction must survive runtime relaunch');
    return previous;
  }
  const capabilities = await request('/api/v1/media/extraction-capabilities');
  assert.equal(capabilities.pdf_text, true);
  assert.equal(capabilities.image_ocr, true);
  assert.equal(capabilities.pdf_ocr, true);
  let original;
  for (const [filename, contentType, expected] of [
    ['invoice.pdf', 'application/pdf', 'INV-104'],
    // Existing vault objects/native picks can have generic MIME metadata.
    ['invoice-scan.png', 'application/octet-stream', '1200'],
    ['invoice-scan.pdf', 'application/pdf', '1200'],
  ]) {
    const bytes = await readFile(new URL(`../apps/core/tests/fixtures/documents/${filename}`, import.meta.url));
    const uploaded = await request('/api/v1/media', {
      method: 'POST', headers: { 'content-type': contentType, 'x-filename': filename }, body: bytes,
    }, filename);
    const { extraction: extracted } = await request(`/api/v1/media/${uploaded.object.id}/extract`, { method: 'POST' }, filename);
    assert.ok(extracted.text.includes(expected), `${filename} must extract its source text`);
    assert.equal(extracted.pages[0].page, 1);
    assert.equal(extracted.pages[0].method, filename === 'invoice.pdf' ? 'embedded_text' : 'ocr');
    const { extraction: cached } = await request(`/api/v1/media/${uploaded.object.id}/extract`, { method: 'POST' }, filename);
    assert.equal(cached.cached, true, 'The second extraction must use the tenant sidecar cache');
    if (filename === 'invoice.pdf') original = uploaded.object;
  }
  const registered = await command('evidence.register', 'runtime-document-evidence', {
    document_type: 'SUPPLIER_BILL', origin_channel: 'WEB', retention_class: 'STANDARD',
    source_media_object_id: original.id, source_bucket: original.bucket,
    source_object_key: original.object_key, checksum_sha256: original.checksum_sha256,
    encryption_status: 'UNENCRYPTED', size_bytes: original.size_bytes,
    version_media_object_id: original.id, detail: {},
  });
  const evidenceId = registered.evidence_id || registered.evidence?.evidence_id;
  assert.ok(evidenceId, 'Registered evidence must identify the document');
  const started = await command('evidence.extract', 'runtime-document-extract', {
    evidence_id: evidenceId, assist_with_ai: false,
  });
  const deadline = performance.now() + 115000;
  let job;
  while (performance.now() < deadline) {
    job = await status(started.job_id);
    if (job.state === 'SUCCEEDED') break;
    assert.ok(['QUEUED', 'LEASED'].includes(job.state), 'The canonical extraction worker must complete');
    await delay(200);
  }
  assert.equal(job?.state, 'SUCCEEDED', 'The canonical worker must finish before the deadline');
  const run = (await request(`/api/v2/finance/reads/evidence/get_extraction_run?run_id=${job.run_id}`)).data;
  assert.equal(run.extracted_fields.suggestions.declared_total, '1250.5000');
  assert.equal(run.extracted_fields.suggestions.vendor_name, 'Acme Supplies');
  return { evidence_id: evidenceId, job_id: started.job_id, run_id: job.run_id };
}
