// The app icon and splash image are the app's own mark (`LogoMark`): the book
// drawing in white on the accent. Regenerate after changing either (macOS;
// `sips` renders the SVG):
//   node apps/mobile/scripts/generate-app-icons.mjs
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import vm from "node:vm";

const root = resolve(import.meta.dirname, "../../..");
const ts = createRequire(join(root, "package.json"))("typescript");

function load(file) {
  const exports = {};
  const { outputText } = ts.transpileModule(
    readFileSync(join(root, file), "utf8"),
    {
      compilerOptions: { module: ts.ModuleKind.CommonJS },
    },
  );
  vm.runInNewContext(outputText, { exports, require: () => ({}) });
  return exports;
}

const { ledgerGlyphs } = load("packages/icons/src/ledger-glyphs.ts");
// The light palette's accent, read from the source so it cannot drift.
const ACCENT = /accent: "(#[0-9a-f]{6})"/i.exec(
  readFileSync(join(root, "packages/design-tokens/src/palette.ts"), "utf8"),
)?.[1];
if (!ACCENT) throw new Error("the light accent was not found");

const SIZE = 1024;
const scratch = mkdtempSync(join(tmpdir(), "app-icons-"));
const out = join(root, "apps/mobile/assets/app");
mkdirSync(out, { recursive: true });

/** The book, `share` of the picture wide, in the middle. */
function book(share, color = "#fff") {
  const { soft, line, solid } = ledgerGlyphs.book;
  const scale = (SIZE * share) / 32;
  const at = (SIZE - 32 * scale) / 2;
  return (
    `<g transform="translate(${at} ${at}) scale(${scale})">` +
    (soft ? `<path d="${soft}" fill="${color}" opacity="0.28"/>` : "") +
    (line
      ? `<path d="${line}" fill="none" stroke="${color}" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"/>`
      : "") +
    (solid ? `<path d="${solid}" fill="${color}"/>` : "") +
    "</g>"
  );
}

function write(name, body, { opaque = false } = {}) {
  const svg = join(scratch, `${name}.svg`);
  writeFileSync(
    svg,
    `<svg xmlns="http://www.w3.org/2000/svg" width="${SIZE}" height="${SIZE}" viewBox="0 0 ${SIZE} ${SIZE}">${body}</svg>`,
  );
  const png = join(out, `${name}.png`);
  const sips = (...args) => execFileSync("sips", args, { stdio: "ignore" });
  if (opaque) {
    // The App Store refuses an icon with an alpha channel; JPEG has none.
    const flat = join(scratch, `${name}.jpg`);
    sips(
      "-s",
      "format",
      "jpeg",
      "-s",
      "formatOptions",
      "100",
      svg,
      "--out",
      flat,
    );
    sips("-s", "format", "png", flat, "--out", png);
  } else sips("-s", "format", "png", svg, "--out", png);
}

const field = `<rect width="${SIZE}" height="${SIZE}" fill="${ACCENT}"/>`;
write("icon", field + book(0.58), { opaque: true });
// Android crops an adaptive icon to its middle two thirds.
write("adaptive-foreground", book(0.4));
write("adaptive-monochrome", book(0.4, "#000"));
write(
  "splash",
  `<rect width="${SIZE}" height="${SIZE}" rx="${SIZE * 0.32}" fill="${ACCENT}"/>` +
    book(0.58),
);
console.log("app icon and splash written to", out);
