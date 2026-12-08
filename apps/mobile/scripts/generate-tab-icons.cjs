/* NativeTabs accepts image sources, but cannot render arbitrary SVG elements.
 * Regenerate these tintable PNGs after changing the five navigation glyphs:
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

/** Points a tab icon is drawn at; the bar shows no labels, so they are large. */
const SIZE = 28;

/** The open tab's glyph: heavier strokes over a soft fill of its shape. Tinting
 * keeps the alpha, so the fill stays lighter than the outline. */
function drawing(glyph, selected) {
  const strokes = (glyph.stroke || [])
    .map(({ d, strokeWidth }) => {
      const width = (strokeWidth ?? 1.7) + (selected ? 0.7 : 0);
      return `<path d="${d}" fill="none" stroke="black" stroke-width="${width}" stroke-linecap="round" stroke-linejoin="round"/>`;
    })
    .join("");
  const shade = selected
    ? (glyph.stroke || [])
        .map(
          ({ d }) =>
            `<path d="${d}" fill="black" fill-opacity="0.22" stroke="none"/>`,
        )
        .join("")
    : "";
  const fills = (glyph.fill || [])
    .map(({ d }) => `<path d="${d}" fill="black"/>`)
    .join("");
  return shade + strokes + fills;
}

/** "+" is the one solid control: a disc with the plus cut out of it. */
const NEW_DISC =
  '<path fill="black" fill-rule="evenodd" d="M12 1a11 11 0 1 1 0 22 11 11 0 0 1 0-22ZM11 6.5V11H6.5v2H11v4.5h2V13h4.5v-2H13V6.5Z"/>';

async function write(name, viewBox, body) {
  for (const scale of [1, 2, 3]) {
    const suffix = scale === 1 ? "" : `@${scale}x`;
    const pixels = SIZE * scale;
    const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${pixels}" height="${pixels}" viewBox="${viewBox}">${body}</svg>`;
    await sharp(Buffer.from(svg))
      .resize(pixels, pixels)
      .png()
      .toFile(path.join(output, `${name}${suffix}.png`));
  }
}

async function run() {
  fs.mkdirSync(output, { recursive: true });
  for (const [name, key] of Object.entries({
    home: "Home",
    inbox: "Inbox",
    ask: "Copilot",
    menu: "Menu",
  })) {
    const glyph = glyphs[key];
    if (!glyph) throw new Error(`Missing shared icon ${key}`);
    await write(name, glyph.viewBox, drawing(glyph, false));
    await write(`${name}-selected`, glyph.viewBox, drawing(glyph, true));
  }
  await write("new", "0 0 24 24", NEW_DISC);
}
run().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
