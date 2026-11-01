/* NativeTabs accepts image sources, but cannot render arbitrary SVG elements.
 * Regenerate these tintable PNGs after changing the four navigation glyphs:
 *   node apps/mobile/scripts/generate-tab-icons.cjs
 * `sharp` may be supplied via LEDGERMIND_SHARP_MODULE if it is not installed
 * in the repository (for example, from the workspace dependency runtime).
 */
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const ts = require("typescript");
const sharp = require(process.env.LEDGERMIND_SHARP_MODULE || "sharp");

const root = path.resolve(__dirname, "../../..");
const source = fs.readFileSync(
  path.join(root, "packages/icons/src/glyphs.ts"),
  "utf8",
);
const compiled = ts.transpileModule(source, {
  compilerOptions: { module: ts.ModuleKind.CommonJS },
}).outputText;
const exportsObject = {};
vm.runInNewContext(compiled, { exports: exportsObject });
const glyphs = exportsObject.iconGlyphs;
const output = path.join(root, "apps/mobile/assets/tab-icons");

async function run() {
  fs.mkdirSync(output, { recursive: true });
  for (const [name, key] of Object.entries({
    home: "Home",
    tasks: "Tasks",
    money: "Wallet",
    ask: "Copilot",
  })) {
    const glyph = glyphs[key];
    if (!glyph) throw new Error(`Missing shared icon ${key}`);
    const strokes = (glyph.stroke || [])
      .map(
        ({ d, strokeWidth }) =>
          `<path d="${d}" fill="none" stroke="black" stroke-width="${strokeWidth ?? 1.7}" stroke-linecap="round" stroke-linejoin="round"/>`,
      )
      .join("");
    const fills = (glyph.fill || [])
      .map(({ d }) => `<path d="${d}" fill="black"/>`)
      .join("");
    const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="${glyph.viewBox}">${strokes}${fills}</svg>`;
    for (const scale of [1, 2, 3]) {
      const suffix = scale === 1 ? "" : `@${scale}x`;
      await sharp(Buffer.from(svg), { density: 72 * scale })
        .resize(24 * scale, 24 * scale)
        .png()
        .toFile(path.join(output, `${name}${suffix}.png`));
    }
  }
}
run().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
