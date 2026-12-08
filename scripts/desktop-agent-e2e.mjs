#!/usr/bin/env node
// End to end without the window: the real local runtime, the real agent host,
// the real agent-browser and a scripted model. This script plays the person: it
// picks a folder, sends a task and approves each card, printing what the card
// showed. Local testing only; it uses a throwaway data directory.
//
//   node scripts/desktop-agent-e2e.mjs [--pg-install /path/to/postgres]
//
// Needs: `cargo build --features local --bin ledgermind-local`,
// `npm -w @finops/agent-host run build`, and Chrome for agent-browser.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { once } from 'node:events';
import { cp, mkdir, mkdtemp, readFile, realpath, rm, symlink, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { setTimeout as delay } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';
import { createModel, script } from './desktop-agent-scripted-model.mjs';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const args = process.argv.slice(2);
const flag = (name) => (args.includes(name) ? args[args.indexOf(name) + 1] : undefined);
const binary = flag('--runtime') ?? join(root, 'target/debug/ledgermind-local');
const agentScript = join(root, 'packages/agent-host/dist/agent-host.mjs');
const platformPackage = { 'darwin-arm64': 'cli-darwin-arm64', 'darwin-x64': 'cli-darwin-x64', 'linux-x64': 'cli-linux-x64-gnu' }[
  `${process.platform}-${process.arch}`
];
const agentBrowser = join(root, 'node_modules/@agent-browser', platformPackage ?? '', 'bin/agent-browser');

const scratch = await realpath(await mkdtemp(join(tmpdir(), 'lm-e2e-')));
const dataDir = join(scratch, 'data');
const folder = join(scratch, 'Books');
await mkdir(dataDir, { recursive: true });
await mkdir(folder, { recursive: true });
await cp(join(root, 'scripts/fixtures/zoho-contacts-sample.csv'), join(folder, 'zoho-contacts.csv'));
// An installed PostgreSQL stands in for the runtime's first-start download.
if (flag('--pg-install')) {
  await mkdir(join(dataDir, 'pg/install'), { recursive: true });
  await symlink(flag('--pg-install'), join(dataDir, 'pg/install', flag('--pg-version') ?? '16.0.0'));
}

const children = [];
const model = createModel(script(folder, 'https://example.com'));
model.listen(0, '127.0.0.1');
await once(model, 'listening');
await writeFile(
  join(dataDir, 'cloud-session.json'),
  JSON.stringify({ token: 'scripted', base_url: `http://127.0.0.1:${model.address().port}/v1`, model: 'scripted' }),
  { mode: 0o600 },
);

let host;
let failed = true;
try {
  const secret = randomBytes(32).toString('hex');
  const runtime = spawn(binary, ['--data-dir', dataDir, '--port', '0'], {
    env: { ...process.env, LEDGERMIND_PARENT_STDIN: '1', LEDGERMIND_LAUNCH_STDIN: '1', RUST_LOG: 'warn' },
    stdio: ['pipe', 'inherit', 'inherit'],
  });
  children.push(runtime);
  runtime.stdin.write(`${secret}\n`);
  let origin;
  for (let i = 0; i < 600 && !origin; i++) {
    assert.equal(runtime.exitCode, null, 'the runtime exited during boot');
    origin = await readFile(join(dataDir, 'server.json'), 'utf8')
      .then((raw) => JSON.parse(raw).origin)
      .catch(() => null);
    if (!origin) await delay(200);
  }
  assert.ok(origin, 'the runtime did not start');
  console.log(`runtime: ${origin}`);

  const anonymous = await fetch(`${origin}/api/v1/local/session`, { method: 'POST' });
  assert.equal(anonymous.status, 401, 'a session without the launch secret must be refused');
  console.log('session without the launch secret: 401');

  host = spawn(process.execPath, [agentScript], { stdio: ['pipe', 'pipe', 'inherit'] });
  children.push(host);
  let state;
  let nextId = 0;
  const waiting = new Map();
  createInterface({ input: host.stdout }).on('line', (line) => {
    const message = JSON.parse(line);
    if (message.event === 'state') state = message.data;
    else if (message.id !== undefined) waiting.get(message.id)?.(message);
  });
  const call = (method, params = {}) =>
    new Promise((done, reject) => {
      const id = ++nextId;
      waiting.set(id, (reply) => (reply.ok ? done(reply.result) : reject(new Error(reply.error))));
      host.stdin.write(`${JSON.stringify({ id, method, params })}\n`);
    });
  const until = async (what, done, seconds = 120) => {
    for (let i = 0; i < seconds * 10; i++) {
      if (state && done(state)) return state;
      await delay(100);
    }
    throw new Error(`timed out waiting for ${what}: ${JSON.stringify({ ...state, items: state?.items?.map(({ image, ...item }) => item) })}`);
  };
  host.stdin.write(`${JSON.stringify({ type: 'start', origin, launchSecret: secret, dataDir, agentBrowser })}\n`);
  await until('the agent host', (s) => s.ready || s.error);
  assert.equal(state.error, null);
  console.log('agent host: paired');

  await call('addFolder', { path: folder });
  console.log(`picked folder: ${folder}`);
  await call('send', { text: 'List my export folder, count the lines, open example.com and preview importing the contacts.' });

  const approved = [];
  for (;;) {
    await until('the next card or the end', (s) => (s.approval && !approved.includes(s.approval.callId)) || (!s.working && s.items.length > 1));
    if (!state.approval) break;
    const card = state.approval;
    approved.push(card.callId);
    console.log(`card: ${card.title} | ${card.facts.map(([k, v]) => `${k}=${v}`).join('; ')}${card.code ? ` | ${card.code}` : ''}`);
    await call('approve', { callId: card.callId });
  }

  const steps = state.items.filter((i) => i.kind === 'step');
  for (const step of steps) console.log(`step: ${step.title} — ${step.status}${step.output ? ` — ${step.output.replace(/\n/g, ' ').slice(0, 120)}` : ''}`);
  const answer = state.items.filter((i) => i.kind === 'copilot').at(-1)?.text ?? '';
  assert.match(answer, /Scripted run finished/);
  assert.deepEqual(steps.map((s) => s.status), ['done', 'done', 'done', 'done']);
  assert.equal(approved.length, 2, 'the command and the new site each asked once');
  assert.match(await readFile(join(folder, 'line-count.txt'), 'utf8'), /zoho-contacts\.csv/);
  assert.ok(steps[2].image, 'a picture of the opened page');

  const offer = state.importOffer;
  assert.ok(offer, 'the import preview is offered to the person');
  console.log(`dry run: ${JSON.stringify(offer.counts)}`);
  for (const row of offer.rows) console.log(`  ${row.action.padEnd(9)} ${row.name}${row.note ? ` (${row.note})` : ''}`);
  assert.ok(offer.counts.create >= 1);
  assert.equal(offer.state, 'ready', 'nothing is imported without the person');

  failed = false;
  console.log('desktop agent end-to-end: PASS');
} finally {
  host?.stdin.end();
  for (const child of children.reverse()) {
    child.stdin?.end();
    if (child.exitCode === null) await Promise.race([once(child, 'exit'), delay(20_000).then(() => child.kill('SIGKILL'))]);
  }
  model.closeAllConnections();
  model.close();
  if (failed && args.includes('--keep')) console.log(`kept ${scratch}`);
  else await rm(scratch, { recursive: true, force: true });
}
