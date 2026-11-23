import { readFileSync } from "node:fs";
import { join } from "node:path";

import {
  darkColors,
  darkPalette,
  lightColors,
  lightPalette,
  type SemanticColors,
  type SpecPalette,
} from "@finops/design-tokens";

/** Requirement 9.1: native colours are the shared specification's palette. */

const specCss = readFileSync(
  join(__dirname, "../../../packages/design-tokens/spec.css"),
  "utf8",
);

/** Custom properties declared in the block that starts with `selector`. */
function declarations(selector: string): Record<string, string> {
  const start = specCss.indexOf(`${selector} {`);
  expect(start).toBeGreaterThanOrEqual(0);
  const end = specCss.indexOf("}", start);
  const out: Record<string, string> = {};
  for (const m of specCss
    .slice(start, end)
    .matchAll(/(--[a-z0-9-]+):\s*(#[0-9a-fA-F]{6})\s*;/g)) {
    out[m[1] as string] = (m[2] as string).toLowerCase();
  }
  return out;
}

const cssName: Record<keyof SpecPalette, string> = {
  bg: "--bg",
  surface: "--surface",
  surface2: "--surface-2",
  border: "--border",
  borderStrong: "--border-strong",
  text: "--text",
  text2: "--text-2",
  text3: "--text-3",
  accent: "--accent",
  accentHover: "--accent-hover",
  accentFg: "--accent-fg",
  danger: "--danger",
  success: "--success",
};

const modes: Array<{
  name: string;
  selector: string;
  palette: SpecPalette;
  colors: SemanticColors;
}> = [
  {
    name: "light",
    selector: ":root",
    palette: lightPalette,
    colors: lightColors,
  },
  {
    name: "dark",
    selector: ':root[data-theme="dark"]',
    palette: darkPalette,
    colors: darkColors,
  },
];

function luminance(hex: string): number {
  const channel = (i: number) => {
    const c = parseInt(hex.slice(1 + i * 2, 3 + i * 2), 16) / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * channel(0) + 0.7152 * channel(1) + 0.0722 * channel(2);
}

function contrast(a: string, b: string): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x) as [
    number,
    number,
  ];
  return (hi + 0.05) / (lo + 0.05);
}

describe.each(modes)(
  "$name native palette",
  ({ selector, palette, colors }) => {
    it("equals the web spec.css tokens, value for value", () => {
      const css = declarations(selector);
      for (const [key, name] of Object.entries(cssName)) {
        expect({ name, value: palette[key as keyof SpecPalette] }).toEqual({
          name,
          value: css[name],
        });
      }
    });

    it("builds every semantic colour from a palette value and nothing else", () => {
      const allowed = new Set(Object.values(palette));
      for (const [key, value] of Object.entries(colors)) {
        expect({ key, allowed: allowed.has(value) }).toEqual({
          key,
          allowed: true,
        });
      }
    });

    it("keeps text at 4.5:1 or better on every surface it sits on", () => {
      const surfaces = [
        colors.bgBase,
        colors.surfacePrimary,
        colors.surfaceSecondary,
      ];
      const text = [
        colors.textPrimary,
        colors.textSecondary,
        colors.textTertiary,
        colors.accentDefault,
        colors.accentStrong,
        colors.dangerDefault,
        colors.positiveDefault,
      ];
      for (const bg of surfaces) {
        for (const fg of text) {
          expect(contrast(fg, bg)).toBeGreaterThanOrEqual(4.5);
        }
      }
      for (const fill of [
        colors.actionDefault,
        colors.actionPressed,
        colors.dangerDefault,
      ]) {
        expect(contrast(colors.textInverse, fill)).toBeGreaterThanOrEqual(4.5);
      }
    });

    it("no longer carries the retired violet and blue scales", () => {
      const retired = [
        "#f4f2ff",
        "#eae7ff",
        "#b9b1ff",
        "#6c63f0",
        "#5d54db",
        "#4e47b9",
        "#eff6ff",
        "#94c6ff",
        "#3b82f6",
        "#2563b8",
      ];
      for (const value of Object.values(colors)) {
        expect(retired).not.toContain(value);
      }
    });

    it("uses the specification's accent for the primary action and its hover for pressed", () => {
      expect(colors.actionDefault).toBe(palette.accent);
      expect(colors.actionPressed).toBe(palette.accentHover);
      expect(colors.accentDefault).toBe(palette.accent);
    });

    it("reduces warning and info to neutral text, so only danger and success are status colours", () => {
      expect(colors.warningDefault).toBe(palette.text);
      expect(colors.infoDefault).toBe(palette.text2);
      expect(colors.warningSubtle).toBe(palette.surface2);
      expect(colors.infoSubtle).toBe(palette.surface2);
      expect(colors.dangerDefault).toBe(palette.danger);
      expect(colors.positiveDefault).toBe(palette.success);
    });
  },
);
