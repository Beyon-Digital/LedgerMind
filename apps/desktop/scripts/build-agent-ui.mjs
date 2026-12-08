// The approval window, bundled with the app (never served by the runtime).
import { build } from 'esbuild';
import { cp, mkdir } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('..', import.meta.url));
const out = `${root}/src-tauri/ui/agent`;

await mkdir(out, { recursive: true });
await cp(`${root}/agent-ui/index.html`, `${out}/index.html`);
await build({
  entryPoints: [`${root}/agent-ui/main.ts`, `${root}/agent-ui/style.css`],
  outdir: out,
  bundle: true,
  format: 'iife',
  target: ['safari17', 'chrome120'],
  logLevel: 'warning',
});
