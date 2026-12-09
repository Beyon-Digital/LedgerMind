import assert from 'node:assert/strict';
import { createServer, request } from 'node:http';
import { once } from 'node:events';
import { mkdtemp, readFile, rm, stat, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { createLanGateway, isPrivateLanAddress, startLanGateway, validateUpstream, writePairingFile } from './local-lan-gateway.mjs';

const CODE = '12AB34CD56';
const TOKEN = 'synthetic.jwt.token';
const LAUNCH = 'fixture-launch-secret-0123456789abcdef';
const SESSION = { token: TOKEN, tenant_id: 'fixture-tenant', user_id: 'fixture-user', expires_in: 43200 };
const MEMBERSHIPS = '{ "tenants": [{ "id": "fixture-tenant", "name": "Fixture workspace" }] }';
async function listen(server) {
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  return `http://127.0.0.1:${server.address().port}`;
}
async function close(server) {
  server.closeAllConnections();
  await new Promise((done) => server.close(done));
}
async function fixture(t, options = {}) {
  const received = [];
  const upstream = createServer(async (req, res) => {
    const chunks = [];
    try { for await (const chunk of req) chunks.push(chunk); } catch { return; }
    const body = Buffer.concat(chunks).toString('utf8');
    received.push({ method: req.method, path: req.url, headers: req.headers, body });
    if (req.url === '/api/v1/local/session') {
      res.writeHead(200, { 'content-type': 'application/json' });
      res.end(JSON.stringify(SESSION));
    } else if (req.url === '/auth/tenants' && req.headers.authorization === 'Bearer forbidden') {
      res.writeHead(403, { 'content-type': 'application/json' });
      res.end('{"error":{"code":"FORBIDDEN","message":"Membership access denied"}}');
    } else if (req.headers.authorization !== `Bearer ${TOKEN}`) {
      res.writeHead(401, { 'content-type': 'application/json' });
      res.end(JSON.stringify({ error: { code: 'UNAUTHENTICATED' } }));
    } else if (req.url === '/auth/tenants') {
      res.writeHead(200, { 'content-type': 'application/json', 'x-canonical-membership': 'present' });
      res.end(MEMBERSHIPS);
    } else if (req.url === '/api/v2/finance/commands/unknown-outcome') {
      res.destroy();
    } else if (req.url === '/api/v1/copilot/runs/fixture/events') {
      res.writeHead(200, { 'content-type': 'text/event-stream', 'cache-control': 'no-cache' });
      res.write('event: started\ndata: {}\n\n');
      if (options.sseFinish) options.sseFinish.then(() => res.end('event: done\ndata: {}\n\n'));
      else res.end('event: done\ndata: {}\n\n');
    } else {
      res.writeHead(207, { 'content-type': 'application/json', 'x-upstream': 'canonical' });
      res.end(JSON.stringify({ received: body }));
    }
  });
  const upstreamOrigin = await listen(upstream);
  const gateway = createLanGateway({ upstream: upstreamOrigin, pairingCode: CODE, launchSecret: async () => `${LAUNCH}\n`, ...options });
  const origin = await listen(gateway.server);
  t.after(async () => { await close(gateway.server); await close(upstream); });
  return { ...gateway, origin, received };
}
const pair = (origin, code = CODE) => fetch(origin + '/api/v1/local/pair', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ code }) });
const auth = { Authorization: `Bearer ${TOKEN}` };

function raw(origin, path, headers = {}) {
  return new Promise((done, reject) => {
    const url = new URL(origin);
    const req = request({ hostname: url.hostname, port: url.port, method: 'GET', path, headers }, async (res) => {
      const chunks = [];
      for await (const chunk of res) chunks.push(chunk);
      done({ status: res.statusCode, body: Buffer.concat(chunks).toString() });
    });
    req.on('error', reject);
    req.end();
  });
}

test('production bind and upstream validation cannot expose public/wildcard or remote destinations', async () => {
  for (const host of ['10.1.2.3', '172.16.0.1', '172.31.255.254', '192.168.29.102']) assert.equal(isPrivateLanAddress(host), true);
  for (const host of ['0.0.0.0', '127.0.0.1', '8.8.8.8', '172.32.0.1', 'localhost', '::', '192.168.1.999']) {
    assert.equal(isPrivateLanAddress(host), false);
    await assert.rejects(startLanGateway({ host }), /private LAN/);
  }
  for (const upstream of ['https://127.0.0.1:8481', 'http://localhost:8481', 'http://192.168.1.1', 'http://user:secret@127.0.0.1', 'http://127.0.0.1/api', 'http://127.0.0.1/?url=other', 'http://127.0.0.1/#fragment']) {
    assert.throws(() => validateUpstream(upstream));
  }
  assert.equal(validateUpstream('http://127.0.0.1:8481').origin, 'http://127.0.0.1:8481');
});

test('health is public but owner session/cloud/local routes and unauthenticated finance stay blocked', async (t) => {
  const { origin, received } = await fixture(t);
  assert.deepEqual(await fetch(origin + '/health').then((r) => r.json()), { status: 'ok' });
  for (const route of ['/api/v1/local/session', '/api/v1/local/status', '/api/v1/local/cloud/connect', '/api/v1/local/gmail/status', '/runtime-config.json', '/graphql', '/dev/token']) {
    const response = await fetch(origin + route, { method: 'POST', headers: auth });
    assert.equal(response.status, 404, route);
  }
  const finance = await fetch(origin + '/api/v2/finance/reads/core/books');
  assert.equal(finance.status, 401);
  assert.equal(received.length, 0);
});

test('pairing is one-time and atomically reserves concurrent redemption', async (t) => {
  const { origin, received, rotatePairingCode } = await fixture(t);
  const responses = await Promise.all([pair(origin), pair(origin)]);
  assert.deepEqual(responses.map((r) => r.status).sort(), [200, 401]);
  assert.deepEqual(await responses.find((r) => r.status === 200).json(), SESSION);
  assert.equal(received.filter((r) => r.path === '/api/v1/local/session').length, 1);
  assert.equal(received.find((r) => r.path === '/api/v1/local/session').headers['x-ledgermind-launch'], LAUNCH);
  assert.equal((await pair(origin)).status, 401);
  rotatePairingCode('ABCDEF1234');
  assert.equal((await pair(origin, 'ABCD-EF12-34')).status, 200);
});

test('only authenticated GET membership discovery crosses the auth boundary unchanged', async (t) => {
  const events = [];
  const { origin, received } = await fixture(t, { onEvent: (event) => events.push(event) });
  const missing = await fetch(origin + '/auth/tenants');
  assert.equal(missing.status, 401);
  assert.equal(received.length, 0, 'A bearer is required before contacting the canonical membership handler');

  const memberships = await fetch(origin + '/auth/tenants', { headers: auth });
  assert.equal(memberships.status, 200);
  assert.equal(memberships.headers.get('x-canonical-membership'), 'present');
  assert.equal(await memberships.text(), MEMBERSHIPS, 'Membership response bytes are not reconstructed by the gateway');
  assert.equal(received[0].method, 'GET');
  assert.equal(received[0].headers.authorization, `Bearer ${TOKEN}`);
  assert.equal(events.at(-1).family, 'auth');

  const forbidden = await fetch(origin + '/auth/tenants', { headers: { Authorization: 'Bearer forbidden' } });
  assert.equal(forbidden.status, 403);
  assert.equal((await forbidden.json()).error.code, 'FORBIDDEN');
  const calls = received.length;
  for (const [method, path] of [['POST', '/auth/tenants'], ['GET', '/auth/workspaces'], ['POST', '/auth/workspaces'], ['GET', '/auth/tenants/']]) {
    assert.equal((await fetch(origin + path, { method, headers: auth })).status, 404, `${method} ${path}`);
  }
  assert.equal(received.length, calls, 'Blocked auth management requests must never reach the backend');
});

test('expired/incorrect codes cannot mint tokens and attempts are rate limited', async (t) => {
  let now = 1000;
  const { origin, received, rotatePairingCode } = await fixture(t, { now: () => now });
  now += 5 * 60 * 1000;
  assert.equal((await pair(origin)).status, 401);
  assert.equal(received.length, 0);
  rotatePairingCode();
  for (let i = 0; i < 9; i++) assert.equal((await pair(origin, '0000000000')).status, 401);
  assert.equal((await pair(origin, '0000000000')).status, 429);
  assert.equal(received.length, 0);
});

test('canonical auth errors are preserved and commands forward exact bytes/keys/scope once without retries', async (t) => {
  const { origin, received } = await fixture(t);
  const bad = await fetch(origin + '/api/v2/finance/reads/core/books', { headers: { Authorization: 'Bearer invalid' } });
  assert.equal(bad.status, 401);
  assert.equal((await bad.json()).error.code, 'UNAUTHENTICATED');
  const body = '{"idempotency_key":"one-attempt","payload":{"amount":"9007199254740993.1250"}}';
  const response = await fetch(origin + '/api/v2/finance/commands/journal.post', { method: 'POST', headers: { ...auth, 'content-type': 'application/json', 'x-tenant-id': 'fixture-tenant', 'x-entity-id': 'fixture-entity', 'x-book-id': 'fixture-book', 'idempotency-key': 'one-attempt', 'x-forwarded-host': 'attacker.invalid' }, body });
  assert.equal(response.status, 207);
  assert.equal(response.headers.get('x-upstream'), 'canonical');
  assert.equal(received.length, 2);
  const call = received[1];
  assert.equal(call.body, body);
  assert.equal(call.headers['x-entity-id'], 'fixture-entity');
  assert.equal(call.headers['x-tenant-id'], 'fixture-tenant');
  assert.equal(call.headers['x-book-id'], 'fixture-book');
  assert.equal(call.headers['idempotency-key'], 'one-attempt');
  assert.equal(call.headers['x-forwarded-host'], undefined);
});

test('SSE responses stream before completion and retain their content type', async (t) => {
  let release;
  const sseFinish = new Promise((done) => { release = done; });
  const { origin } = await fixture(t, { sseFinish });
  const response = await fetch(origin + '/api/v1/copilot/runs/fixture/events', { headers: auth });
  assert.equal(response.headers.get('content-type'), 'text/event-stream');
  const reader = response.body.getReader();
  const first = await reader.read();
  assert.match(new TextDecoder().decode(first.value), /event: started/);
  release();
  let remaining = '';
  while (true) { const { value, done } = await reader.read(); if (done) break; remaining += new TextDecoder().decode(value); }
  assert.match(remaining, /event: done/);
});

test('uploads are bounded before forwarding when length is known; malformed host/origin/path cannot bypass routing', async (t) => {
  const { origin, received } = await fixture(t, { maxUploadBytes: 32 });
  const large = await fetch(origin + '/api/v1/media', { method: 'POST', headers: auth, body: 'a'.repeat(33) });
  assert.equal(large.status, 413);
  for (const path of ['/api/v2/finance/../../v1/local/session', '/api/v2/finance/%2e%2e/%2e%2e/v1/local/session', '/api/v2/finance/%2F..%2F..%2Fv1/local/session', '//127.0.0.1:8481/api/v1/local/session', 'http://127.0.0.1:8481/api/v1/local/session', '/api/v2/finance/reads%5ccore', '/api/v2/finance/reads/core#fragment']) {
    assert.equal((await raw(origin, path, auth)).status, 400, path);
  }
  assert.equal((await raw(origin, '/health', { Host: 'attacker.invalid' })).status, 400);
  assert.equal((await raw(origin, '/health', { Origin: 'https://attacker.invalid' })).status, 400);
  assert.equal(received.length, 0);
});

test('private pairing file replacement is atomic and permissioned even over an existing permissive file', async (t) => {
  const directory = await mkdtemp(join(tmpdir(), 'ledgermind-pair-test-'));
  t.after(() => rm(directory, { recursive: true, force: true }));
  const path = join(directory, 'pairing.json');
  await writeFile(path, 'old', { mode: 0o644 });
  const data = { code: CODE, server_url: 'http://192.168.1.2:8483' };
  await writePairingFile(path, data);
  assert.deepEqual(JSON.parse(await readFile(path, 'utf8')), data);
  if (process.platform !== 'win32') assert.equal((await stat(path)).mode & 0o777, 0o600);
});


test('an ambiguous upstream command failure is never retried and safe counters omit secrets/identifiers', async (t) => {
  const events = [];
  const { origin, received, counters } = await fixture(t, { onEvent: (event) => events.push(event) });
  await pair(origin);
  const response = await fetch(origin + '/api/v2/finance/commands/unknown-outcome', { method: 'POST', headers: { ...auth, 'content-type': 'application/json' }, body: '{"idempotency_key":"only-once"}' });
  assert.equal(response.status, 502);
  assert.equal(received.filter((r) => r.path.endsWith('/unknown-outcome')).length, 1);
  assert.equal(counters.pairings_succeeded, 1);
  assert.equal(counters.requests_forwarded, 1);
  assert.equal(events[0].event, 'pairing_succeeded');
  const read = await fetch(origin + '/api/v2/finance/reads/core/books?private=secret', { headers: auth });
  await read.text();
  assert.equal(events.at(-1).family, 'finance');
  assert.equal(events.at(-1).status, 207);
  const serialized = JSON.stringify(events);
  for (const secret of [CODE, TOKEN, 'fixture-tenant', 'only-once', 'private=secret']) assert.equal(serialized.includes(secret), false);
});

test('chunked uploads exceeding the cap are aborted without a complete upstream effect', async (t) => {
  const { origin, received } = await fixture(t, { maxUploadBytes: 32 });
  const url = new URL(origin);
  const status = await new Promise((done, reject) => {
    const req = request({ hostname: url.hostname, port: url.port, path: '/api/v1/media', method: 'POST', headers: auth }, (res) => { res.resume(); res.on('end', () => done(res.statusCode)); });
    req.on('error', reject);
    req.write('a'.repeat(20));
    req.end('b'.repeat(20));
  });
  assert.equal(status, 413);
  assert.equal(received.length, 0);
});
