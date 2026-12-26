#!/usr/bin/env node
// Exercise the actual built sidecar and a close/relaunch of the same database.
// This does not load a user's database, call an LLM, or write financial entries.
import assert from 'node:assert/strict';
import { randomBytes } from 'node:crypto';
import { spawn, spawnSync } from 'node:child_process';
import { mkdir, mkdtemp, readFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';
import { resolveTarget, verifyInputs } from './desktop-build.mjs';
import { checkTaxRuntime } from './smoke-desktop-tax.mjs';
import { checkDocumentRuntime } from './smoke-desktop-documents.mjs';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
let taxRuntimeReopened = false;
let documentRuntime;
const target = resolveTarget(['--target', process.argv[2]], undefined, undefined);
const { sidecar, webDir } = verifyInputs(join(root, 'apps', 'desktop', 'src-tauri'), target);
// Include spaces as in macOS Application Support and Windows user profiles.
// Native temp paths also exercise macOS's short Unix-socket path limit.
const scratch = await mkdtemp(join(tmpdir(), 'ledgermind runtime smoke-'));
let dataDir = join(scratch, 'first computer');
await mkdir(dataDir);
const childEnv = { ...process.env, RUST_LOG: 'warn', LEDGERMIND_PARENT_STDIN: '1', LEDGERMIND_LAUNCH_STDIN: '1', LEDGERMIND_WORKSPACE_NAME: 'Smoke Shop' };
// The runtime must use the models in its executable, not developer overrides.
delete childEnv.LEDGERMIND_OCR_MODELS_DIR;

function startRuntime() {
  const runtime = { stderr: '', exited: false, exitCode: undefined, spawnError: undefined };
  runtime.child = spawn(sidecar, ['--data-dir', dataDir, '--web-dir', webDir, '--port', '0'], {
    env: childEnv,
    detached: process.platform !== 'win32',
    windowsHide: true,
    stdio: ['pipe', 'ignore', 'pipe'],
  });
  // Mirror the shell: this launch's secret is the first line of stdin.
  runtime.launchSecret = randomBytes(32).toString('hex');
  runtime.child.stdin.write(`${runtime.launchSecret}\n`);
  runtime.exit = new Promise((done) => {
    runtime.child.once('exit', (code) => { runtime.exitCode = code; runtime.exited = true; done(); });
    runtime.child.once('error', (error) => { runtime.spawnError = error; runtime.exited = true; done(); });
  });
  // An early runtime failure can close the pipe before cleanup calls end().
  // The recorded process exit/spawn error remains the failure authority.
  runtime.child.stdin.on('error', () => {});
  runtime.child.stderr.on('data', (chunk) => { runtime.stderr = `${runtime.stderr}${chunk}`.slice(-8000); });
  return runtime;
}

async function exitedWithin(runtime, milliseconds) {
  if (runtime.exited) return true;
  const timer = new AbortController();
  try {
    return await Promise.race([
      runtime.exit.then(() => true),
      delay(milliseconds, false, { signal: timer.signal }),
    ]);
  } finally {
    timer.abort();
  }
}

async function stopRuntime(runtime, requireGraceful = false) {
  // Match the shell's cross-platform lifecycle: closing only our own stdin
  // pipe asks the runtime to drain workers and stop PostgreSQL gracefully.
  runtime.child.stdin.end();
  const graceful = await exitedWithin(runtime, 15000);
  if (!graceful && runtime.child.pid) {
    if (process.platform === 'win32') {
      spawnSync('taskkill', ['/PID', String(runtime.child.pid), '/T', '/F'], {
        stdio: 'ignore', windowsHide: true, timeout: 5000,
      });
    } else {
      runtime.child.kill('SIGTERM');
      if (!await exitedWithin(runtime, 3000)) {
        try { process.kill(-runtime.child.pid, 'SIGKILL'); } catch { /* already stopped */ }
      }
    }
    if (!await exitedWithin(runtime, 5000)) runtime.child.kill('SIGKILL');
    assert.ok(await exitedWithin(runtime, 5000), 'Runtime could not be reaped after forced cleanup');
  }
  if (requireGraceful) {
    assert.ok(graceful, `Runtime did not stop gracefully after its parent pipe closed. ${runtime.stderr}`);
    assert.equal(runtime.exitCode, 0, `Runtime shutdown failed. ${runtime.stderr}`);
    await assert.rejects(readFile(join(dataDir, 'server.json')), { code: 'ENOENT' });
    await assert.rejects(readFile(join(dataDir, 'pg', 'data', 'postmaster.pid')), { code: 'ENOENT' });
  }
}

async function json(origin, path, options = {}) {
  const response = await fetch(new URL(path, origin), { ...options, signal: AbortSignal.timeout(10000) });
  assert.equal(response.status, 200, `${path} must answer 200`);
  return response.json();
}

async function checkRuntime(runtime) {
  let origin;
  const deadline = performance.now() + 120000;
  while (performance.now() < deadline) {
    if (runtime.exited) throw new Error(`Runtime exited during bootstrap: ${runtime.spawnError?.message || runtime.stderr}`);
    try {
      const discovery = JSON.parse(await readFile(join(dataDir, 'server.json'), 'utf8'));
      if (discovery.pid === runtime.child.pid && /^http:\/\/127\.0\.0\.1:\d+$/.test(discovery.origin)) {
        await json(discovery.origin, '/health');
        origin = discovery.origin;
        break;
      }
    } catch { /* bootstrap has not published a ready listener yet */ }
    await delay(200);
  }
  assert.ok(origin, `Runtime did not boot within 120 seconds. ${runtime.stderr}`);
  const config = await json(origin, '/runtime-config.json');
  assert.equal(config.local, true);
  assert.equal(config.desktop, true);
  const spa = await fetch(origin, { signal: AbortSignal.timeout(10000) });
  assert.equal(spa.status, 200);
  assert.match(spa.headers.get('content-type') || '', /text\/html/);
  assert.match(await spa.text(), /<html/i);
  const anonymous = await fetch(new URL('/api/v1/local/status', origin), { signal: AbortSignal.timeout(10000) });
  assert.equal(anonymous.status, 401, 'Local status must remain bearer-gated');
  const refused = await fetch(new URL('/api/v1/local/session', origin), { method: 'POST', signal: AbortSignal.timeout(10000) });
  assert.equal(refused.status, 401, 'A session needs this launch\'s secret');
  await assert.rejects(readFile(join(dataDir, 'launch-secret')), { code: 'ENOENT' });
  const session = await json(origin, '/api/v1/local/session', { method: 'POST', headers: { 'x-ledgermind-launch': runtime.launchSecret } });
  assert.ok(session.token && session.tenant_id && session.user_id, 'A new local runtime must provision a usable session');
  const headers = { Authorization: `Bearer ${session.token}`, 'x-tenant-id': session.tenant_id };
  const status = await json(origin, '/api/v1/local/status', { headers });
  assert.equal(status.mode, 'local');
  assert.equal(status.ocr.models_bundled, true, 'Desktop packages must contain the OCR models');
  await json(origin, '/api/v2/finance/capabilities', { headers });
  // The name given at setup is the one that prints on documents.
  const profile = await json(origin, '/api/v2/finance/reads/context/get_entity_profile', { headers });
  assert.equal(profile.data.display_name, 'Smoke Shop');
  assert.equal(profile.data.legal_name, 'Smoke Shop');
  const entities = await json(origin, '/api/v2/finance/identity/entities', { headers });
  assert.deepEqual(entities.items.map((entity) => entity.display_name), ['Smoke Shop']);
  const tax = await checkTaxRuntime(origin, headers, taxRuntimeReopened);
  taxRuntimeReopened = true;
  documentRuntime = await checkDocumentRuntime(origin, headers, documentRuntime);
  return { tenant: session.tenant_id, user: session.user_id, tax, document: documentRuntime };
}

/** One request to the app's backup tool, run by the Node the app bundles. */
async function books(request) {
  const node = join(root, 'apps', 'desktop', 'src-tauri', 'binaries',
    `ledgermind-agent-node-${target}${process.platform === 'win32' ? '.exe' : ''}`);
  const child = spawn(node, [join(root, 'apps', 'desktop', 'books', 'main.ts')], {
    stdio: ['pipe', 'pipe', 'inherit'], windowsHide: true,
  });
  let output = '';
  child.stdout.on('data', (chunk) => { output += chunk; });
  child.stdin.write(`${JSON.stringify(request)}\n`);
  await new Promise((done, failed) => { child.once('exit', done); child.once('error', failed); });
  const answer = JSON.parse(output.trim().split('\n').at(-1));
  assert.ok(answer.ok, `${request.op}: ${answer.error}`);
  return answer.result;
}

/** Back the books up, restore them as on another computer, and open them there. */
async function checkBackup() {
  const file = join(scratch, 'Smoke.lmbackup');
  const app = '0.1.0';
  const made = await books({ op: 'backup', dataDir, file, workspace: 'Smoke', app, includeKey: true });
  assert.equal(made.about.postgres, 18);
  const other = join(scratch, 'other computer');
  await mkdir(other);
  const ready = await books({ op: 'prepare', dataDir: other, file, runtime: sidecar, app });
  assert.notEqual(ready.records, 'unreadable');
  await books({ op: 'putInPlace', dataDir: other });
  await books({ op: 'export', dataDir: other, into: scratch, workspace: 'Smoke' });
  dataDir = other;
}

let runtime;
try {
  runtime = startRuntime();
  const first = await checkRuntime(runtime);
  await stopRuntime(runtime, true);
  runtime = startRuntime();
  const reopened = await checkRuntime(runtime);
  assert.deepEqual(reopened, first, 'Relaunch must preserve the same local tenant and user');
  await stopRuntime(runtime, true);
  await checkBackup();
  runtime = startRuntime();
  assert.deepEqual(await checkRuntime(runtime), first, 'A restored backup must hold the same books');
  await stopRuntime(runtime, true);
  console.log('Desktop runtime smoke passed: bundled PostgreSQL/OCR, SPA, local auth/finance API, PDF/image/scan extraction, durable extraction worker, graceful close, same-database relaunch, backup restored into a second data folder, export, exact tax draft revisions, replay and historical previews.');
} finally {
  if (runtime && !runtime.exited) await stopRuntime(runtime);
  await rm(scratch, { recursive: true, force: true, maxRetries: 5, retryDelay: 500 });
}
