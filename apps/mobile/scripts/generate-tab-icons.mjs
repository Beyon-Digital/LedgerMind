// The native tab bar takes images, not vectors. Regenerate after changing a tab
// glyph (macOS; `sips` renders SVG with transparency):
//   node apps/mobile/scripts/generate-tab-icons.mjs
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import vm from "node:vm";

const root = resolve(import.meta.dirname, "../../..");
const ts = createRequire(join(root, "package.json"))("typescript");
const source = readFileSync(join(root, "packages/icons/src/ledger-glyphs.ts"), "utf8");
const exportsObject = {};
vm.runInNewContext(
  ts.transpileModule(source, { compilerOptions: { module: ts.ModuleKind.CommonJS } }).outputText,
  { exports: exportsObject },
);

/** Points a tab icon is drawn at; the bar shows no labels, so they are large. */
const SIZE = 30;
const scratch = mkdtempSync(join(tmpdir(), "tab-icons-"));
const out = join(root, "apps/mobile/assets/tab-icons");

const glyphs = exportsObject.ledgerGlyphs;
const round = 'stroke-linecap="round" stroke-linejoin="round"';
const stroked = (d, color = "#000") =>
  `<path d="${d}" fill="none" stroke="${color}" stroke-width="2.4" ${round}/>`;
const filled = (d, color = "#000") =>
  `<path d="${d}" fill="${color}" stroke="${color}" stroke-width="2.4" ${round}/>`;

/* The open tab: the same drawing filled in, with its detail cut out (white in a
 * mask removes nothing; black in it cuts). Tinting uses only the transparency. */
const SOLID = {
  home: { fill: glyphs.home.soft + "M4 15 16 4l12 11", cut: `<path d="${glyphs.home.solid}" fill="#000"/>` },
  inbox: {
    fill: "M4 18l4-11a3 3 0 0 1 3-2h10a3 3 0 0 1 3 2l4 11v6a4 4 0 0 1-4 4H8a4 4 0 0 1-4-4Z",
    cut: stroked("M8 18h3a5 5 0 0 0 10 0h3"),
  },
  new: { fill: "M16 4a12 12 0 1 0 .01 0Z", cut: stroked("M16 10.5v11M10.5 16h11") },
  ask: { fill: glyphs.ask.soft, cut: `<path d="${glyphs.ask.solid}" fill="#000"/>` },
  menu: { fill: glyphs.menu.line, cut: "" },
};

for (const name of Object.keys(SOLID)) {
  const glyph = glyphs[name];
  for (const selected of [false, true]) {
    const px = SIZE * 3;
    // "+" is the one action, so it is solid whether or not it is "open".
    const solid = selected || name === "new";
    const body = solid
      ? `<mask id="m"><rect width="32" height="32" fill="#fff"/>${SOLID[name].cut}</mask>` +
        `<g mask="url(#m)">${filled(SOLID[name].fill)}</g>`
      : (glyph.soft ? `<path d="${glyph.soft}" fill="#000" opacity="0.28"/>` : "") +
        stroked(glyph.line) +
        (glyph.solid ? `<path d="${glyph.solid}" fill="#000"/>` : "");
    const file = `${name}${selected ? "-selected" : ""}@3x`;
    const input = join(scratch, `${file}.svg`);
    writeFileSync(
      input,
      `<svg xmlns="http://www.w3.org/2000/svg" width="${px}" height="${px}" viewBox="0 0 32 32">${body}</svg>`,
    );
    execFileSync("sips", ["-s", "format", "png", input, "--out", join(out, `${file}.png`)], { stdio: "ignore" });
  }
}
console.log("tab icons written to", out);
