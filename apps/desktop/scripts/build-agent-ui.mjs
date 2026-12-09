// The shell's own pages (the approval window and the splash screen), bundled
// with the app and never served by the runtime.
import { build } from 'esbuild';
import { appendFile, cp, mkdir } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import { areas } from '../../../packages/design-tokens/src/areas.ts';
import { ledgerGlyphs } from '../../../packages/icons/src/ledger-glyphs.ts';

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
await build({
  entryPoints: [`${root}/splash-ui/style.css`],
  outfile: `${root}/src-tauri/ui/splash.css`,
  bundle: true,
  target: ['safari17', 'chrome120'],
  logLevel: 'warning',
});

// The splash runs no script, so its icon tiles are written into the stylesheet
// from the same icon set and area colours as the rest of the app.
const tiles = {
  sales: 'money-in',
  banking: 'bank',
  purchases: 'receipt',
  tax: 'tax',
};
const white = (d, attributes) => (d ? `<path d="${d}" ${attributes}/>` : '');
const rules = Object.entries(tiles).map(([area, name]) => {
  const { soft, line, solid } = ledgerGlyphs[name];
  const svg = [
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32" fill="none">',
    white(soft, 'fill="white" fill-opacity="0.28"'),
    white(line, 'stroke="white" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"'),
    white(solid, 'fill="white"'),
    '</svg>',
  ].join('');
  const { from, to } = areas[area];
  return `.slip.${area}{background-image:url("data:image/svg+xml,${encodeURIComponent(svg)}"),linear-gradient(135deg,${from},${to})}`;
});
await appendFile(`${root}/src-tauri/ui/splash.css`, `${rules.join('\n')}\n`);
