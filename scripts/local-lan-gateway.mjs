#!/usr/bin/env node
// Local testing only: expose the authenticated perimeter on one private LAN
// interface while the canonical backend and unrestricted session mint stay
// loopback-only. No financial command is retried or rewritten here.
import { createServer, request as httpRequest } from 'node:http';
import { createHash, randomBytes, timingSafeEqual } from 'node:crypto';
import { mkdir, open, readFile, rename, rm } from 'node:fs/promises';
import { homedir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { isIPv4 } from 'node:net';

export const MAX_UPLOAD_BYTES = 25 * 1024 * 1024;
const CODE_TTL_MS = 5 * 60 * 1000;
const ATTEMPT_WINDOW_MS = 60 * 1000;
const MAX_ATTEMPTS = 10;
const HOP_HEADERS = new Set(['connection', 'keep-alive', 'proxy-authenticate', 'proxy-authorization', 'te', 'trailer', 'transfer-encoding', 'upgrade', 'forwarded', 'x-forwarded-for', 'x-forwarded-host', 'x-forwarded-proto']);
const PRIVATE_FILE = resolve(dirname(fileURLToPath(import.meta.url)), '../.local-data/lan-pairing.json');

export function isPrivateLanAddress(host) {
  if (!isIPv4(host)) return false;
  const [a, b] = host.split('.').map(Number);
  return a === 10 || (a === 172 && b >= 16 && b <= 31) || (a === 192 && b === 168);
}

export function validateUpstream(value) {
  const url = new URL(value);
  if (url.protocol !== 'http:' || url.hostname !== '127.0.0.1' || url.username || url.password || url.pathname !== '/' || url.search || url.hash) {
    throw new Error('The upstream must be an HTTP loopback origin at 127.0.0.1.');
  }
  return url;
}

const codeHash = (code) => createHash('sha256').update(code).digest();
const normalizeCode = (code) => typeof code === 'string' ? code.replace(/[\s-]/g, '').toUpperCase() : '';
export const newPairingCode = () => randomBytes(5).toString('hex').toUpperCase();

function reply(res, status, code, message) {
  if (res.headersSent || res.destroyed) return;
  res.writeHead(status, { 'content-type': 'application/json', 'cache-control': 'no-store', 'x-content-type-options': 'nosniff' });
  res.end(JSON.stringify({ error: { code, message } }));
}

function readBody(req, maxBytes) {
  return new Promise((done, reject) => {
    const parts = [];
    let received = 0;
    let exceeded = false;
    req.on('data', (chunk) => {
      received += chunk.length;
      if (received > maxBytes) {
        if (!exceeded) reject(Object.assign(new Error('Body limit exceeded'), { status: 413 }));
        exceeded = true;
        return;
      }
      if (!exceeded) parts.push(chunk);
    });
    req.on('end', () => { if (!exceeded) done(Buffer.concat(parts)); });
    req.on('error', reject);
    req.on('aborted', () => reject(new Error('Request aborted')));
  });
}

function cleanHeaders(headers) {
  const connectionTokens = String(headers.connection || '').toLowerCase().split(',').map((name) => name.trim());
  return Object.fromEntries(Object.entries(headers).filter(([name]) => !HOP_HEADERS.has(name.toLowerCase()) && !connectionTokens.includes(name.toLowerCase())));
}

function allowedRoute(path, method) {
  // Native workspace discovery is an existing canonical read. No other
  // authentication, workspace-management or device-auth surface is exposed.
  if (path === '/auth/tenants') return method === 'GET';
  if (path === '/mcp') return true;
  if (path === '/api/v1/preferences') return true;
  if (path === '/api/v1/media' || path.startsWith('/api/v1/media/')) return true;
  return path.startsWith('/api/v2/finance/') || path.startsWith('/api/v1/copilot/');
}

function safeTarget(raw) {
  if (typeof raw !== 'string' || raw.length > 16384 || !raw.startsWith('/') || raw.startsWith('//') || /[\\\x00-\x20\x7f]/.test(raw)) return null;
  const rawPath = raw.split('?')[0];
  // Perimeter paths use fixed operation names and UUIDs. Query strings retain
  // their encoding/cursors, but escaped or ambiguous routing paths are refused.
  if (!/^\/[A-Za-z0-9._~/-]*$/.test(rawPath) || rawPath.split('/').some((part) => part === '.' || part === '..')) return null;
  try {
    const parsed = new URL(raw, 'http://127.0.0.1');
    if (parsed.pathname !== rawPath || parsed.hash) return null;
    return { path: parsed.pathname, target: parsed.pathname + parsed.search };
  } catch { return null; }
}

/** Where a headless runtime publishes the secret its session mint requires. */
export function defaultLaunchSecretFile(env = process.env, platform = process.platform) {
  if (env.LEDGERMIND_LAUNCH_SECRET_FILE) return env.LEDGERMIND_LAUNCH_SECRET_FILE;
  const base = platform === 'darwin' ? join(homedir(), 'Library', 'Application Support')
    : platform === 'win32' ? env.LOCALAPPDATA || join(homedir(), 'AppData', 'Local')
    : env.XDG_DATA_HOME || join(homedir(), '.local', 'share');
  return join(env.LEDGERMIND_DATA_DIR || join(base, 'app.ledgermind.desktop'), 'launch-secret');
}

async function localSession(upstream, launchSecret) {
  const secret = (await launchSecret()).trim();
  return new Promise((done, reject) => {
    const request = httpRequest(new URL('/api/v1/local/session', upstream), { method: 'POST', headers: { 'content-length': '0', 'x-ledgermind-launch': secret }, timeout: 10000 }, (response) => {
      const chunks = [];
      let size = 0;
      response.on('data', (chunk) => {
        size += chunk.length;
        if (size > 16384) { response.destroy(); reject(new Error('Invalid session response')); }
        else chunks.push(chunk);
      });
      response.on('error', reject);
      response.on('end', () => {
        try {
          const value = JSON.parse(Buffer.concat(chunks).toString('utf8'));
          if (response.statusCode !== 200 || typeof value.token !== 'string' || !value.token || typeof value.tenant_id !== 'string' || typeof value.user_id !== 'string') throw new Error('Local session unavailable');
          done(value);
        } catch { reject(new Error('Local session unavailable')); }
      });
    });
    request.on('timeout', () => request.destroy(new Error('Session timeout')));
    request.on('error', reject);
    request.end();
  });
}

/** The factory does not listen. The CLI validates its private bind address;
 * tests bind the factory to loopback with a synthetic canonical upstream. */
export function createLanGateway({ upstream: upstreamValue, pairingCode = newPairingCode(), now = Date.now, maxUploadBytes = MAX_UPLOAD_BYTES, onEvent = () => {}, launchSecret = () => readFile(defaultLaunchSecretFile(), 'utf8') }) {
  const upstream = validateUpstream(upstreamValue);
  let expectedHash;
  let expiresAt;
  let consumed;
  const attempts = new Map();
  const counters = { pairings_succeeded: 0, requests_forwarded: 0, responses_completed: 0 };
  const emit = (event, details = {}) => onEvent({ event, ...details, counters: { ...counters } });
  function rotatePairingCode(code = newPairingCode()) {
    const normalized = normalizeCode(code);
    if (!/^[0-9A-F]{10,64}$/.test(normalized)) throw new Error('A pairing code needs at least ten hexadecimal characters.');
    expectedHash = codeHash(normalized);
    expiresAt = now() + CODE_TTL_MS;
    consumed = false;
    return { code: normalized, expires_at: new Date(expiresAt).toISOString() };
  }
  rotatePairingCode(pairingCode);
  const server = createServer({ maxHeaderSize: 32 * 1024 }, async (req, res) => {
    const localAddress = req.socket.localAddress?.replace(/^::ffff:/, '');
    const expectedHost = `${localAddress}:${req.socket.localPort}`;
    if (req.headers.host !== expectedHost || (req.headers.origin && req.headers.origin !== `http://${expectedHost}`)) {
      reply(res, 400, 'INVALID_GATEWAY_HOST', 'Use the configured local LAN address.');
      return;
    }
    const target = safeTarget(req.url);
    if (!target) { reply(res, 400, 'INVALID_GATEWAY_PATH', 'This request path is unavailable.'); return; }
    if (target.path === '/health' && req.method === 'GET') {
      res.writeHead(200, { 'content-type': 'application/json', 'cache-control': 'no-store' });
      res.end(JSON.stringify({ status: 'ok' }));
      return;
    }
    if (target.path === '/api/v1/local/pair' && req.method === 'POST') {
      const peer = req.socket.remoteAddress || 'unknown';
      const time = now();
      for (const [key, record] of attempts) if (time - record.started >= ATTEMPT_WINDOW_MS) attempts.delete(key);
      const record = attempts.get(peer) || { started: time, count: 0 };
      record.count += 1;
      attempts.set(peer, record);
      if (record.count > MAX_ATTEMPTS) { reply(res, 429, 'PAIRING_RATE_LIMITED', 'Wait a minute before trying to pair again.'); return; }
      try {
        if (String(req.headers['content-type'] || '').split(';')[0].trim().toLowerCase() !== 'application/json') throw new Error('Invalid pairing body');
        const body = JSON.parse((await readBody(req, 4096)).toString('utf8'));
        const provided = normalizeCode(body?.code);
        const matches = /^[0-9A-F]{10,64}$/.test(provided) && timingSafeEqual(expectedHash, codeHash(provided));
        if (!matches || consumed || time >= expiresAt) {
          reply(res, 401, 'PAIRING_CODE_INVALID', 'This pairing code is incorrect, used or expired.');
          return;
        }
        // Reserve synchronously before any await: concurrent redemption can
        // mint only one session. An ambiguous upstream outcome burns the code.
        consumed = true;
        const session = await localSession(upstream, launchSecret);
        res.writeHead(200, { 'content-type': 'application/json', 'cache-control': 'no-store' });
        res.end(JSON.stringify(session));
        counters.pairings_succeeded += 1;
        emit('pairing_succeeded');
      } catch (error) {
        reply(res, error.status === 413 ? 413 : consumed ? 503 : 400, consumed ? 'LOCAL_PAIRING_UNAVAILABLE' : 'INVALID_PAIRING_REQUEST', consumed ? 'Pairing could not complete. Request a new code on the Mac.' : 'Enter a pairing code using the local connection form.');
      }
      return;
    }
    if (!allowedRoute(target.path, req.method)) { reply(res, 404, 'GATEWAY_ROUTE_UNAVAILABLE', 'This local route is unavailable over LAN.'); return; }
    if (!/^Bearer \S{1,16384}$/.test(req.headers.authorization || '')) { reply(res, 401, 'UNAUTHENTICATED', 'Pair this device with the local Mac first.'); return; }
    const length = req.headers['content-length'];
    if (length !== undefined && (!/^\d+$/.test(length) || Number(length) > maxUploadBytes)) {
      reply(res, 413, 'PAYLOAD_TOO_LARGE', 'The maximum local upload is 25 MiB.');
      return;
    }
    const headers = cleanHeaders(req.headers);
    headers.host = upstream.host;
    counters.requests_forwarded += 1;
    const family = target.path === '/auth/tenants' ? 'auth' : target.path.startsWith('/api/v2/finance/') ? 'finance' : target.path.startsWith('/api/v1/copilot/') ? 'copilot' : target.path.startsWith('/api/v1/media') ? 'media' : target.path === '/mcp' ? 'mcp' : 'preferences';
    const proxy = httpRequest({ hostname: upstream.hostname, port: upstream.port || 80, method: req.method, path: target.target, headers }, (response) => {
      if (res.destroyed || res.writableEnded) { response.destroy(); return; }
      res.writeHead(response.statusCode || 502, cleanHeaders(response.headers));
      res.once('finish', () => { counters.responses_completed += 1; emit('proxy_response', { method: req.method, family, status: res.statusCode }); });
      response.on('error', () => res.destroy());
      response.pipe(res);
    });
    // No retries, including after ambiguous financial outcomes. The caller's
    // idempotency key, scope headers and bytes are forwarded exactly once.
    let size = 0;
    req.on('data', (chunk) => {
      size += chunk.length;
      if (size > maxUploadBytes) {
        req.unpipe(proxy);
        proxy.destroy();
        reply(res, 413, 'PAYLOAD_TOO_LARGE', 'The maximum local upload is 25 MiB.');
      }
    });
    proxy.on('error', () => reply(res, 502, 'LOCAL_BACKEND_UNAVAILABLE', 'The local backend is unavailable. Check the Mac.'));
    req.on('aborted', () => proxy.destroy());
    res.on('close', () => { if (!res.writableEnded) proxy.destroy(); });
    req.pipe(proxy);
  });
  server.requestTimeout = 30000;
  server.headersTimeout = 10000;
  server.keepAliveTimeout = 5000;
  return { server, rotatePairingCode, counters };
}

export async function writePairingFile(path, data) {
  await mkdir(dirname(path), { recursive: true, mode: 0o700 });
  const temporary = `${path}.${randomBytes(8).toString('hex')}.tmp`;
  try {
    const file = await open(temporary, 'wx', 0o600);
    try { await file.writeFile(JSON.stringify(data, null, 2) + '\n'); } finally { await file.close(); }
    await rename(temporary, path);
  } finally { await rm(temporary, { force: true }); }
}

export async function startLanGateway({ host, port = 8483, upstream = 'http://127.0.0.1:8481', pairingFile = PRIVATE_FILE, onEvent = () => {}, launchSecretFile = defaultLaunchSecretFile() }) {
  if (!isPrivateLanAddress(host)) throw new Error('Pass --host with the Mac\'s explicit private LAN IPv4 address.');
  if (!Number.isInteger(port) || port < 1 || port > 65535) throw new Error('Pass a port from 1 to 65535.');
  const code = newPairingCode();
  const gateway = createLanGateway({ upstream, pairingCode: code, onEvent, launchSecret: () => readFile(launchSecretFile, 'utf8') });
  await new Promise((done, reject) => { gateway.server.once('error', reject); gateway.server.listen(port, host, done); });
  const saveCode = async (pair) => writePairingFile(pairingFile, { server_url: `http://${host}:${port}`, ...pair });
  try { await saveCode({ code, expires_at: new Date(Date.now() + CODE_TTL_MS).toISOString() }); }
  catch (error) { await new Promise((done) => gateway.server.close(done)); throw error; }
  let rotation = Promise.resolve();
  const rotate = () => {
    rotation = rotation.then(() => saveCode(gateway.rotatePairingCode())).catch(() => { process.stderr.write('Could not save a new local pairing code.\n'); });
  };
  process.on('SIGUSR1', rotate);
  gateway.server.once('close', () => process.off('SIGUSR1', rotate));
  return { ...gateway, pairingFile };
}

async function main() {
  const values = { host: process.env.LEDGERMIND_LAN_HOST, port: Number(process.env.LEDGERMIND_LAN_PORT || 8483), upstream: process.env.LEDGERMIND_LAN_UPSTREAM || 'http://127.0.0.1:8481', pairingFile: PRIVATE_FILE, launchSecretFile: defaultLaunchSecretFile() };
  const names = new Map([['--host', 'host'], ['--port', 'port'], ['--upstream', 'upstream'], ['--pairing-file', 'pairingFile'], ['--launch-secret-file', 'launchSecretFile']]);
  const args = process.argv.slice(2);
  for (let i = 0; i < args.length; i += 2) {
    const key = names.get(args[i]);
    if (!key || !args[i + 1]) throw new Error('Usage: local-lan-gateway.mjs --host PRIVATE_IP [--port 8483] [--upstream http://127.0.0.1:8481] [--pairing-file PATH] [--launch-secret-file PATH]');
    values[key] = key === 'port' ? Number(args[i + 1]) : args[i + 1];
  }
  const gateway = await startLanGateway({ ...values, onEvent: (event) => process.stdout.write(JSON.stringify({ ...event, at: new Date().toISOString() }) + '\n') });
  process.stdout.write(JSON.stringify({ status: 'listening', pid: process.pid, address: values.host, port: values.port, pairing_file: gateway.pairingFile }) + '\n');
  let stopping = false;
  const stop = () => {
    if (stopping) return;
    stopping = true;
    const deadline = setTimeout(() => gateway.server.closeAllConnections(), 15000);
    deadline.unref();
    gateway.server.close(() => { clearTimeout(deadline); process.exit(0); });
    gateway.server.closeIdleConnections();
  };
  process.on('SIGTERM', stop);
  process.on('SIGINT', stop);
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  main().catch(() => { process.stderr.write('Local LAN gateway could not start. Check its private bind address, upstream and pairing-file path.\n'); process.exitCode = 1; });
}
