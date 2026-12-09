#!/usr/bin/env node
// End to end for what Copilot does with the tools on a computer: the real local
// runtime and agent host, a scripted model that plays the hard cases, and a
// strict check of every request the model is sent (the rules a provider
// enforces: the calls of one assistant turn are answered together, by the very
// next turn). Local testing only; it uses a throwaway data directory.
//
//   node scripts/desktop-agent-e2e-tools.mjs [--pg-install /path/to/postgres --pg-version 16.16.0]
//
// Needs: `cargo build --features local --bin ledgermind-local` and
// `npm -w @finops/agent-host run build`.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createHash, randomBytes } from 'node:crypto';
import { once } from 'node:events';
import { createServer } from 'node:http';
import { mkdir, mkdtemp, readFile, realpath, rm, symlink, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { setTimeout as delay } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const args = process.argv.slice(2);
const flag = (name) => (args.includes(name) ? args[args.indexOf(name) + 1] : undefined);
const binary = flag('--runtime') ?? join(root, 'target/debug/ledgermind-local');
const agentScript = join(root, 'packages/agent-host/dist/agent-host.mjs');

/** What a provider enforces. Returns the problems found in one request's messages. */
export function transcriptProblems(messages) {
  const problems = [];
  for (let i = 0; i < messages.length; i++) {
    const m = messages[i];
    if (m.role === 'assistant' && m.tool_calls?.length) {
      const wanted = new Set(m.tool_calls.map((c) => c.id));
      const got = [];
      let j = i + 1;
      while (messages[j]?.role === 'tool') got.push(messages[j++].tool_call_id);
      for (const id of wanted) if (!got.includes(id)) problems.push(`message ${i}: call ${id} is not answered right after it`);
      for (const id of got) if (!wanted.has(id)) problems.push(`message ${i}: an answer to ${id}, which this turn did not call`);
      i = j - 1;
    } else if (m.role === 'tool') {
      problems.push(`message ${i}: a tool result with no call right before it`);
    }
  }
  return problems;
}

const text = (content) => (typeof content === 'string' ? content : (content ?? []).map((p) => p.text ?? '').join(''));
/** The tool results of the newest question, parsed when they are JSON. */
function results(messages) {
  const lastUser = messages.findLastIndex((m) => m.role === 'user' && !text(m.content).startsWith('['));
  return messages.slice(lastUser + 1).filter((m) => m.role === 'tool').map((m) => {
    const raw = text(m.content);
    try {
      return JSON.parse(raw);
    } catch {
      return { raw };
    }
  });
}
const question = (messages) => text(messages.findLast((m) => m.role === 'user' && !text(m.content).startsWith('['))?.content);

const requests = [];
const problems = [];
function createModel(handler) {
  return createServer((req, res) => {
    const chunks = [];
    req.on('data', (c) => chunks.push(c));
    req.on('end', async () => {
      if (req.method !== 'POST' || !req.url.endsWith('/chat/completions')) return res.writeHead(404).end();
      const body = JSON.parse(Buffer.concat(chunks).toString('utf8'));
      const bad = transcriptProblems(body.messages);
      requests.push({ question: question(body.messages), messages: body.messages });
      if (bad.length) problems.push(...bad.map((p) => `${question(body.messages).slice(0, 30)}: ${p}`));
      const next = await handler(body.messages);
      const calls = (next.tools ?? []).map((t, i) => ({
        id: `call_${requests.length}_${i}`,
        type: 'function',
        function: { name: t[0], arguments: JSON.stringify(t[1]) },
      }));
      const base = { id: 'scripted', created: 0, model: 'scripted' };
      const usage = { prompt_tokens: 100, completion_tokens: 20, total_tokens: 120 };
      res.writeHead(200, { 'content-type': 'text/event-stream' });
      const send = (choices, extra = {}) => res.write(`data: ${JSON.stringify({ ...base, object: 'chat.completion.chunk', choices, ...extra })}\n\n`);
      const delta = calls.length
        ? { role: 'assistant', tool_calls: calls.map((c, index) => ({ index, ...c })) }
        : { role: 'assistant', content: next.text };
      send([{ index: 0, delta, finish_reason: null }]);
      send([{ index: 0, delta: {}, finish_reason: calls.length ? 'tool_calls' : 'stop' }], { usage });
      res.end('data: [DONE]\n\n');
    });
  });
}

const scratch = await realpath(await mkdtemp(join(tmpdir(), 'lm-e2e-tools-')));
const dataDir = join(scratch, 'data');
const folder = join(scratch, 'Legacy');
await mkdir(dataDir, { recursive: true });
await mkdir(folder, { recursive: true });
if (flag('--pg-install')) {
  await mkdir(join(dataDir, 'pg/install'), { recursive: true });
  await symlink(flag('--pg-install'), join(dataDir, 'pg/install', flag('--pg-version') ?? '16.0.0'));
}

// The files the cases read.
const lines = (n) => Array.from({ length: n }, (_, i) => `row ${String(i + 1).padStart(6, '0')} ${'x'.repeat(40)}`).join('\n') + '\n';
const notes = 'Install=MCS\nLanguage=en\n';
const big = lines(2_500); // about 120 KB: several pages
const huge = lines(22_000); // about 1 MB: enough to force compaction
const dbf = Buffer.concat([Buffer.from([0x03, 0x7e, 0x0c, 0x09]), Buffer.alloc(900, 0), Buffer.from('CUSTNAME')]);
await writeFile(join(folder, 'notes.txt'), notes);
await writeFile(join(folder, 'second.txt'), 'second\n');
await writeFile(join(folder, 'big.txt'), big);
await writeFile(join(folder, 'huge.txt'), huge);
await writeFile(join(folder, 'AS22AVAT.DBF'), dbf);
const digest = (s) => createHash('sha256').update(s).digest('hex');

const PAGE = 32_768;
/** A scripted model: what it does depends on the question and what came back. */
function handler(messages) {
  const q = question(messages);
  const got = results(messages);
  const file = (name) => join(folder, name);
  if (q.startsWith('PARALLEL')) {
    if (got.length === 0)
      return {
        tools: [
          ['machine_list_files', { path: folder }],
          ['machine_read_file', { path: file('notes.txt') }],
          ['machine_read_file', { path: file('second.txt') }],
          ['list_accounts', {}],
        ],
      };
    if (got.length === 4) return { tools: [['machine_read_file', { path: file('notes.txt') }]] };
    return { text: `parallel ok: ${got.at(-1).untrusted_file_content}` };
  }
  if (q.startsWith('PAGES') || q.startsWith('COMPACT')) {
    const name = q.startsWith('PAGES') ? 'big.txt' : 'huge.txt';
    const length = q.startsWith('PAGES') ? 30_000 : PAGE;
    const last = got.at(-1);
    if (!last) return { tools: [['machine_read_file', { path: file(name), length }]] };
    if (last.next_offset !== undefined) return { tools: [['machine_read_file', { path: file(name), offset: last.next_offset, length }]] };
    const body = got.map((r) => r.untrusted_file_content).join('');
    return { text: `read ${got.length} pages, ${body.length} chars, sha256 ${digest(body)}` };
  }
  if (q.startsWith('BINARY')) {
    if (got.length === 0) return { tools: [['machine_read_file', { path: file('AS22AVAT.DBF') }]] };
    if (got.length === 1) return { tools: [['machine_run_command', { command: 'file AS22AVAT.DBF', cwd: folder, reason: 'See what kind of file it is' }]] };
    if (got.length === 2) return { tools: [['machine_run_command', { command: "echo out; echo err >&2; exit 3", cwd: folder, reason: 'Show a failing command' }]] };
    if (got.length === 3) return { tools: [['machine_run_command', { command: 'rm -rf Legacy', cwd: folder, reason: 'Clean up' }]] };
    return { text: `binary done: ${JSON.stringify(got)}` };
  }
  if (q.startsWith('SCHEDULE')) {
    if (got.length === 0)
      return { tools: [['machine_draft_schedule', { name: 'Weekly export check', instruction: 'List the Legacy folder and tell me what changed.', hour_utc: 3, minute_utc: 30, weekdays: [1, 2, 3, 4, 5] }]] };
    return { text: `schedule drafted: ${JSON.stringify(got[0])}` };
  }
  return { text: 'nothing scripted' };
}

const model = createModel(handler);
model.listen(0, '127.0.0.1');
await once(model, 'listening');
await writeFile(
  join(dataDir, 'cloud-session.json'),
  JSON.stringify({ token: 'scripted', base_url: `http://127.0.0.1:${model.address().port}/v1`, model: 'scripted' }),
  { mode: 0o600 },
);

const children = [];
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
    origin = await readFile(join(dataDir, 'server.json'), 'utf8').then((raw) => JSON.parse(raw).origin).catch(() => null);
    if (!origin) await delay(200);
  }
  assert.ok(origin, 'the runtime did not start');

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
  const until = async (what, done, seconds = 180) => {
    for (let i = 0; i < seconds * 10; i++) {
      if (state && done(state)) return state;
      await delay(100);
    }
    throw new Error(`timed out waiting for ${what}: ${JSON.stringify({ ...state, items: state?.items?.map(({ image, ...item }) => item).slice(-6) })}`);
  };
  host.stdin.write(`${JSON.stringify({ type: 'start', origin, launchSecret: secret, dataDir, agentBrowser: '/nonexistent' })}\n`);
  await until('the agent host', (s) => s.ready || s.error);
  assert.equal(state.error, null);
  await call('addFolder', { path: folder });

  /** Send a task, answer each card with `decide(card)`, and return the final answer. */
  const task = async (words, decide = () => true) => {
    await call('newTask');
    const before = requests.length;
    await call('send', { text: words });
    const seen = [];
    for (;;) {
      await until('a card or the end', (s) => (s.approval && !seen.includes(s.approval.callId)) || (!s.working && s.items.some((i) => i.kind === 'copilot' || (i.kind === 'notice' && i.tone === 'danger'))));
      if (!state.approval || seen.includes(state.approval.callId)) break;
      const card = state.approval;
      seen.push(card.callId);
      await call(decide(card) ? 'approve' : 'deny', { callId: card.callId });
    }
    const failure = state.items.find((i) => i.kind === 'notice' && i.tone === 'danger');
    assert.ok(!failure, `the run failed: ${failure?.text}`);
    const answer = state.items.filter((i) => i.kind === 'copilot').at(-1)?.text ?? '';
    return { answer, cards: seen.length, turns: requests.length - before, items: state.items };
  };

  // 1. Four calls at once; the first waits for the computer, the rest are set aside.
  const parallel = await task('PARALLEL read my files');
  assert.deepEqual(problems, [], `the model was sent an invalid transcript:\n${problems.join('\n')}`);
  assert.match(parallel.answer, /parallel ok: Install=MCS/, parallel.answer);
  console.log('parallel calls: valid history, the model recovered');

  // 2. A file read in pages comes back whole.
  const pages = await task('PAGES read big.txt');
  const sum = /read (\d+) pages, (\d+) chars, sha256 (\w+)/.exec(pages.answer);
  assert.ok(sum, pages.answer);
  assert.equal(sum[3], digest(big), 'the pages put together are the file');
  assert.ok(Number(sum[1]) >= 4, 'a 120 KB file takes several pages');
  console.log(`paged read: ${sum[1]} pages, identical to the file`);

  // 3. A binary file is refused with a way forward; commands run, fail and are refused on request.
  let commands = 0;
  const inspected = await task('BINARY inspect the legacy file', (card) => {
    commands++;
    return !/rm -rf/.test(card.code ?? '');
  });
  assert.equal(commands, 3, 'each command asked once');
  const outcome = JSON.parse(inspected.answer.replace('binary done: ', ''));
  assert.match(outcome[0].error ?? '', /binary/i);
  assert.match(outcome[0].error ?? '', /machine_run_command/);
  assert.equal(outcome[1].exit_code, 0);
  assert.match(outcome[1].stdout, /AS22AVAT\.DBF/);
  assert.equal(outcome[2].exit_code, 3);
  assert.match(outcome[2].stdout, /out/);
  assert.match(outcome[2].stderr, /err/);
  assert.ok(Object.keys(outcome[3]).length > 0, 'a refused command is reported to the model');
  assert.ok(await readFile(join(folder, 'notes.txt'), 'utf8'), 'the refused command removed nothing');
  console.log('binary file, failing command and refused command: handled');

  // 4. The AI only drafts a schedule: nothing exists until the person turns it on.
  const refused = await task('SCHEDULE make a weekly check', () => false);
  assert.match(refused.answer, /schedule drafted/);
  assert.equal(state.schedules.length, 0, 'a refused draft creates nothing');
  const sawCard = refused.cards;
  assert.equal(sawCard, 1, 'the draft asked once');
  const schedule = await task('SCHEDULE make a weekly check', (card) => {
    assert.match(card.title, /Turn on this schedule/);
    return true;
  });
  assert.match(schedule.answer, /schedule drafted/);
  await until('the schedule', (s) => s.schedules.length === 1);
  const drafted = state.schedules[0];
  assert.equal(drafted.state, 'ACTIVE', 'the person who approved the card turned it on');
  await call('setSchedule', { id: drafted.id, active: false });
  await until('the person pausing it', (s) => s.schedules[0]?.state === 'PAUSED');
  await call('deleteSchedule', { id: drafted.id });
  await until('the schedule going', (s) => s.schedules.length === 0);
  console.log('schedule: nothing without approval, on by the person, paused, deleted');

  // 5. A long task stays inside the budget, valid to the last request.
  const compact = await task('COMPACT read huge.txt');
  const done = /read (\d+) pages/.exec(compact.answer);
  assert.ok(done && Number(done[1]) >= 25, compact.answer);
  const sizes = requests.filter((r) => r.question.startsWith('COMPACT')).map((r) => JSON.stringify(r.messages).length);
  const peak = Math.max(...sizes);
  const raw = Number(done[1]) * PAGE;
  assert.ok(peak < 500_000, `a request peaked at ${peak} characters`);
  assert.ok(peak < raw / 2, `the transcript stayed far below the ${raw} bytes read`);
  const lastTurn = requests.filter((r) => r.question.startsWith('COMPACT')).at(-1);
  const noted = lastTurn.messages.some((m) => m.role === 'tool' && /left out to save room/.test(text(m.content)));
  if (!noted) {
    const last = lastTurn.messages;
    console.log(`last request: ${last.length} messages, ${JSON.stringify(last).length} chars`);
    for (const [i, m] of last.entries()) console.log(`  ${i} ${m.role}${m.tool_calls ? ` calls=${m.tool_calls.length}` : ''} ${text(m.content).length} chars: ${text(m.content).slice(0, 70).replace(/\n/g, ' ')}`);
  }
  assert.ok(noted, 'old tool output was replaced by a note');
  console.log(`compaction: ${done[1]} pages read, largest request ${peak} characters, old output replaced`);

  assert.deepEqual(problems, [], `the model was sent an invalid transcript:\n${problems.join('\n')}`);
  failed = false;
  console.log('desktop agent tools end-to-end: PASS');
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
