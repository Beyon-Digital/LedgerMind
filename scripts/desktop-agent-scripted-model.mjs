#!/usr/bin/env node
// A scripted OpenAI-compatible model for exercising the desktop agent end to
// end without an AI account. Local testing only: it listens on 127.0.0.1, calls
// no one, and plays a fixed list of tool calls, one per model turn, then says
// what came back.
//
//   node scripts/desktop-agent-scripted-model.mjs --folder /abs/folder [--port 8499] [--site https://example.com]
//
// Point a local runtime at it with <data>/cloud-session.json:
//   {"token":"scripted","base_url":"http://127.0.0.1:8499/v1","model":"scripted"}
import { createServer } from 'node:http';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

export function script(folder, site) {
  return [
    ['machine_list_files', { path: folder }],
    ['machine_run_command', { command: 'wc -l *.csv > line-count.txt && cat line-count.txt', cwd: folder, reason: 'Count the lines in your export files' }],
    ['machine_browser_open', { url: site }],
    ['machine_preview_import', { path: join(folder, 'zoho-contacts.csv'), source: 'zoho', role: 'CUSTOMER' }],
  ];
}

/** The next turn, given how many tool results follow the last question. */
export function turn(messages, steps) {
  const lastUser = messages.findLastIndex((m) => m.role === 'user');
  const results = messages.slice(lastUser + 1).filter((m) => m.role === 'tool');
  if (results.length < steps.length) {
    const [name, args] = steps[results.length];
    return { tool: { id: `call_${results.length + 1}_${Date.now()}`, name, arguments: JSON.stringify(args) } };
  }
  const summary = results.map((m, i) => `${i + 1}. ${steps[i][0]}: ${String(typeof m.content === 'string' ? m.content : JSON.stringify(m.content)).slice(0, 160)}`);
  return { text: `Scripted run finished.\n${summary.join('\n')}` };
}

const usage = { prompt_tokens: 100, completion_tokens: 20, total_tokens: 120 };

export function createModel(steps) {
  return createServer((req, res) => {
    const chunks = [];
    req.on('data', (c) => chunks.push(c));
    req.on('end', () => {
      if (req.method !== 'POST' || !req.url.endsWith('/chat/completions')) {
        res.writeHead(404).end();
        return;
      }
      const body = JSON.parse(Buffer.concat(chunks).toString('utf8'));
      const next = turn(body.messages, steps);
      const message = next.tool
        ? { role: 'assistant', content: null, tool_calls: [{ id: next.tool.id, type: 'function', function: { name: next.tool.name, arguments: next.tool.arguments } }] }
        : { role: 'assistant', content: next.text };
      const finish = next.tool ? 'tool_calls' : 'stop';
      process.stdout.write(`turn: ${next.tool?.name ?? 'answer'}\n`);
      const base = { id: 'scripted', created: 0, model: 'scripted' };
      if (!body.stream) {
        res.writeHead(200, { 'content-type': 'application/json' });
        res.end(JSON.stringify({ ...base, object: 'chat.completion', choices: [{ index: 0, message, finish_reason: finish }], usage }));
        return;
      }
      res.writeHead(200, { 'content-type': 'text/event-stream' });
      const send = (choices, extra = {}) => res.write(`data: ${JSON.stringify({ ...base, object: 'chat.completion.chunk', choices, ...extra })}\n\n`);
      const delta = next.tool
        ? { role: 'assistant', tool_calls: [{ index: 0, ...message.tool_calls[0] }] }
        : { role: 'assistant', content: next.text };
      send([{ index: 0, delta, finish_reason: null }]);
      send([{ index: 0, delta: {}, finish_reason: finish }], { usage });
      res.end('data: [DONE]\n\n');
    });
  });
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  const args = process.argv.slice(2);
  const value = (flag, fallback) => (args.includes(flag) ? args[args.indexOf(flag) + 1] : fallback);
  const folder = value('--folder');
  if (!folder) {
    process.stderr.write('Pass --folder with the folder the agent was given.\n');
    process.exit(2);
  }
  const port = Number(value('--port', '8499'));
  createModel(script(resolve(folder), value('--site', 'https://example.com'))).listen(port, '127.0.0.1', () =>
    process.stdout.write(`scripted model on http://127.0.0.1:${port}/v1\n`),
  );
}
