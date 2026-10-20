import assert from 'node:assert/strict';

// Synthetic draft percentages for an isolated runtime check, not statutory rules.
// The caller owns the local runtime and its authentication headers. This module
// never requests, logs, returns, or persists session tokens.
const PROFILE_PATH = '/api/v2/finance/reads/tax/profile';
const COMMAND_PATH = '/api/v2/finance/commands/tax.profile.save';
const SOURCE_REFS = ['test-fixture:percentage-only'];

function input(rate, expectedVersion) {
  return {
    country: 'GB',
    entity_kind: 'COMPANY',
    period_start: '2026-01-01',
    period_end: '2026-12-31',
    plugin_id: 'custom-rules',
    plugin_version: '1',
    expected_version: expectedVersion,
    source_refs: [...SOURCE_REFS],
    custom_codes: [{
      code: 'EXAMPLE',
      name: 'Test fixture only',
      jurisdiction: 'GB',
      inclusive: false,
      components: [{ name: 'Example', rate, account_number: '2000' }],
    }],
  };
}

function assertProfile(profile, version) {
  assert.ok(profile && typeof profile === 'object', 'Saved profile must exist');
  assert.equal(profile.version, version);
  assert.equal(profile.country, 'GB');
  assert.equal(profile.entity_kind, 'COMPANY');
  assert.equal(profile.period_start, '2026-01-01');
  assert.equal(profile.period_end, '2026-12-31');
  assert.equal(profile.jurisdiction, 'GB');
  assert.equal(profile.plugin_id, 'custom-rules');
  assert.equal(profile.plugin_version, '1');
  assert.equal(profile.calculator_version, 'decimal-tax-v1');
  assert.equal(profile.status, 'DRAFT');
  assert.equal(profile.readiness, 'REVIEW_REQUIRED');
  assert.deepEqual(profile.source_refs, SOURCE_REFS);
  assert.match(profile.snapshot_digest, /^[a-f0-9]{64}$/);
  assert.ok(typeof profile.entity_id === 'string' && profile.entity_id.length > 0);
  assert.ok(typeof profile.created_by === 'string' && profile.created_by.length > 0);
  assert.ok(Number.isFinite(Date.parse(profile.created_at)), 'Profile has a persisted creation time');
  assert.equal(profile.codes.length, 1);
  assert.equal(profile.codes[0].code, 'EXAMPLE');
}

function assertPreview(preview, profile, taxAmount, grossAmount) {
  assert.equal(preview.entity_id, profile.entity_id);
  assert.equal(preview.profile_version, profile.version);
  assert.equal(preview.snapshot_digest, profile.snapshot_digest);
  assert.equal(preview.plugin_id, 'custom-rules');
  assert.equal(preview.plugin_version, '1');
  assert.equal(preview.calculator_version, 'decimal-tax-v1');
  assert.equal(preview.document_date, '2026-06-01');
  assert.equal(preview.status, 'DRAFT');
  assert.equal(preview.requires_review, true);
  assert.deepEqual(preview.source_refs, SOURCE_REFS);
  assert.equal(preview.calculation.tax_amount, taxAmount);
  assert.equal(preview.calculation.gross_amount, grossAmount);
}

export async function checkTaxRuntime(origin, headers, reopened = false) {
  async function request(path, { method = 'GET', body, status = 200 } = {}) {
    const requestHeaders = new Headers(headers);
    if (body !== undefined) requestHeaders.set('content-type', 'application/json');
    const response = await fetch(new URL(path, origin), {
      method,
      headers: requestHeaders,
      body: body === undefined ? undefined : JSON.stringify(body),
      signal: AbortSignal.timeout(10000),
    });
    assert.equal(response.status, status, `${method} ${path} must return ${status}`);
    const result = await response.json();
    if (status === 200) assert.equal(result.ok, true, `${path} must return a successful envelope`);
    return result;
  }

  async function readProfile(version) {
    const path = version === undefined ? PROFILE_PATH : `${PROFILE_PATH}?version=${version}`;
    return (await request(path)).data.profile;
  }

  async function preview(version, documentDate = '2026-06-01', status = 200) {
    const query = new URLSearchParams({
      profile_version: String(version), code: 'EXAMPLE',
      amount: '100.0000', document_date: documentDate,
    });
    const result = await request(`/api/v2/finance/reads/tax/preview?${query}`, { status });
    return status === 200 ? result.data : result;
  }

  const catalog = (await request(
    '/api/v2/finance/reads/tax/catalog?country=GB&entity_kind=PERSONAL&as_of=2026-06-01',
  )).data;
  assert.equal(catalog.country, 'GB');
  assert.equal(catalog.entity_kind, 'PERSONAL');
  assert.equal(catalog.filing_available, false);
  assert.equal(catalog.income_tax_available, false);
  assert.equal(catalog.can_configure, true);
  assert.ok(catalog.engines.some(engine => engine.plugin_id === 'custom-rules' && engine.plugin_version === '1'));

  let originalProfile;
  let originalPreview;
  if (!reopened) {
    assert.equal(await readProfile(), null, 'Initial runtime must start without a tax profile');
    const payload = input('7.125', 0);
    const firstRequest = { idempotency_key: 'runtime-tax-profile-1', payload };
    const saved = await request(COMMAND_PATH, { method: 'POST', body: firstRequest });
    assert.equal(saved.replayed, false);
    assert.equal(saved.state, 'SUCCEEDED');
    originalProfile = saved.receipt.result.profile;
    assertProfile(originalProfile, 1);

    const replay = await request(COMMAND_PATH, { method: 'POST', body: firstRequest });
    assert.equal(replay.replayed, true);
    assert.deepEqual(replay.receipt, saved.receipt, 'Retry must recover the original receipt');
    assert.equal(saved.effects.length, 1);
    assert.equal(replay.effects.length, 1);
    assert.equal(replay.effects[0].effect_kind, 'TAX_PROFILE_DRAFT');
    assert.ok(Number.isFinite(Date.parse(replay.effects[0].created_at)), 'Replay reads the persisted effect timestamp');
    // insert_effects derives the initial response without reading generated
    // created_at; replay reads that timestamp. All other fields must match.
    const replayedEffect = { ...replay.effects[0], created_at: saved.effects[0].created_at };
    assert.deepEqual(replayedEffect, saved.effects[0]);

    const conflict = await request(COMMAND_PATH, {
      method: 'POST', status: 409,
      body: { idempotency_key: 'runtime-tax-profile-conflict', payload },
    });
    assert.equal(conflict.error.code, 'VERSION_CONFLICT');
    assert.deepEqual(await readProfile(), originalProfile, 'Replay and conflict cannot create another revision');
    originalPreview = await preview(1);
    assertPreview(originalPreview, originalProfile, '7.1250', '107.1250');

    const revised = await request(COMMAND_PATH, {
      method: 'POST',
      body: { idempotency_key: 'runtime-tax-profile-2', payload: input('9.25', 1) },
    });
    assert.equal(revised.replayed, false);
    assert.equal(revised.state, 'SUCCEEDED');
    assertProfile(revised.receipt.result.profile, 2);
    assert.deepEqual(await readProfile(), revised.receipt.result.profile);
  }

  // This section is read-only. A reopened runtime never resaves either rule.
  const current = await readProfile();
  const historical = await readProfile(1);
  assertProfile(current, 2);
  assertProfile(historical, 1);
  assert.equal(current.entity_id, historical.entity_id);
  assert.equal(current.created_by, historical.created_by);
  assert.notEqual(current.snapshot_digest, historical.snapshot_digest);
  const first = await preview(1);
  const second = await preview(2);
  assertPreview(first, historical, '7.1250', '107.1250');
  assertPreview(second, current, '9.2500', '109.2500');
  if (originalProfile !== undefined) {
    assert.deepEqual(historical, originalProfile, 'Revision 2 cannot change revision 1');
    assert.deepEqual(first, originalPreview, 'An old preview must remain byte-stable');
  }
  const outsidePeriod = await preview(1, '2027-01-01', 400);
  assert.equal(outsidePeriod.error.code, 'INVALID_REQUEST');

  // Safe, comparable evidence for the parent smoke script; no credentials.
  return {
    entityId: current.entity_id,
    profileVersion: current.version,
    revision1Digest: historical.snapshot_digest,
    revision2Digest: current.snapshot_digest,
    revision1Tax: first.calculation.tax_amount,
    revision2Tax: second.calculation.tax_amount,
  };
}
