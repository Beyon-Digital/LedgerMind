import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { areas } from "@finops/design-tokens";

const theme = readFileSync(resolve(__dirname, "../../../../packages/ui/src/tailwind.css"), "utf8");

/** How much black `area-shaded` lays over a gradient, from the theme itself. */
const shade = Number(theme.match(/--area-shade: rgb\(0 0 0 \/ ([\d.]+)\)/)?.[1]);

/** The contrast of white text on a shaded colour (WCAG 2). */
function contrastWithWhite(hex: string): number {
  const [r, g, b] = [1, 3, 5].map((at) => {
    const channel = (parseInt(hex.slice(at, at + 2), 16) * (1 - shade)) / 255;
    return channel <= 0.04045 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4;
  });
  return 1.05 / (0.2126 * r! + 0.7152 * g! + 0.0722 * b! + 0.05);
}

describe("area colours on the web", () => {
  it("has one gradient class per area, in the tokens' own colours", () => {
    for (const [name, { from, to }] of Object.entries(areas)) {
      const rule = theme.match(new RegExp(`@utility bg-area-${name} \\{[^}]*\\}`))?.[0];
      expect(rule, name).toContain(`linear-gradient(135deg, ${from}, ${to})`);
    }
  });

  it("keeps small white text readable on every shaded gradient", () => {
    for (const [name, { from, to }] of Object.entries(areas)) {
      expect(contrastWithWhite(from), `${name} from`).toBeGreaterThanOrEqual(4.5);
      expect(contrastWithWhite(to), `${name} to`).toBeGreaterThanOrEqual(4.5);
    }
  });
});
