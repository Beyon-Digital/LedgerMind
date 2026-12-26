import { readFile } from "node:fs/promises";
import { createRequire } from "node:module";
import path from "node:path";
import satori from "satori";
import sharp from "sharp";
import mark from "../../../web/public/brand/ledger-mark.svg?raw";
import { SITE_NAME, SITE_URL } from "../config";
import { lightPalette } from "./tokens";

/**
 * Open Graph images, drawn when the site is built: the page's line in the
 * display serif on the page colour, with the brand mark. Text is converted to
 * outlines, so the result does not depend on fonts installed on the machine.
 */
const require = createRequire(path.join(process.cwd(), "package.json"));

type Weight = 400 | 500 | 600;
interface FontSpec {
  name: string;
  file: string;
  weight: Weight;
}

const FONTS: FontSpec[] = [
  { name: "Inter", file: "@fontsource/inter/files/inter-latin-500-normal.woff", weight: 500 },
  { name: "Inter", file: "@fontsource/inter/files/inter-latin-600-normal.woff", weight: 600 },
  {
    name: "Source Serif 4",
    file: "@fontsource/source-serif-4/files/source-serif-4-latin-500-normal.woff",
    weight: 500,
  },
];

let fonts: Promise<{ name: string; data: Buffer; weight: Weight; style: "normal" }[]> | undefined;

function loadFonts() {
  fonts ??= Promise.all(
    FONTS.map(async (font) => ({
      name: font.name,
      data: await readFile(require.resolve(font.file)),
      weight: font.weight,
      style: "normal" as const,
    })),
  );
  return fonts;
}

type Style = Record<string, string | number>;
interface Node {
  type: string;
  key: null;
  props: {
    style?: Style;
    children?: (Node | string)[] | string;
    src?: string;
    width?: number;
    height?: number;
  };
}

function box(style: Style, children: (Node | string)[] | string): Node {
  return { type: "div", key: null, props: { style: { display: "flex", ...style }, children } };
}

export async function renderOgImage(line: string): Promise<Buffer> {
  const palette = lightPalette;
  const markSrc = `data:image/svg+xml;base64,${Buffer.from(mark).toString("base64")}`;
  const tree = box(
    {
      width: "100%",
      height: "100%",
      flexDirection: "column",
      justifyContent: "space-between",
      padding: 80,
      backgroundColor: palette.bg,
      color: palette.text,
      fontFamily: "Inter",
    },
    [
      box({ alignItems: "center", gap: 20, fontSize: 34, fontWeight: 600 }, [
        { type: "img", key: null, props: { src: markSrc, width: 64, height: 64 } },
        SITE_NAME,
      ]),
      box(
        {
          fontFamily: "Source Serif 4",
          fontWeight: 500,
          fontSize: 88,
          lineHeight: 1.06,
          letterSpacing: -2,
          maxWidth: 980,
        },
        line || SITE_NAME,
      ),
      box({ alignItems: "center", gap: 24, fontSize: 28, fontWeight: 500, color: palette.text2 }, [
        box({ width: 96, height: 8, borderRadius: 4, backgroundColor: palette.accent }, []),
        new URL(SITE_URL).host,
      ]),
    ],
  );

  const svg = await satori(tree as unknown as Parameters<typeof satori>[0], {
    width: 1200,
    height: 630,
    fonts: await loadFonts(),
  });
  return sharp(Buffer.from(svg)).png({ compressionLevel: 9, palette: true }).toBuffer();
}
