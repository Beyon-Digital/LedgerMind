/**
 * Type scale — Figma `LM / Type` styles, design_version 2.0.1.
 * Inter everywhere; JetBrains Mono is reserved for technical/source
 * identifiers. Money values render tabular figures where the platform
 * supports it (fontVariant / font-feature-settings).
 */
export const fontFamily = {
  sans: "Inter",
  mono: "JetBrains Mono",
} as const;

export interface TypeStyle {
  fontSize: number;
  lineHeight: number;
  fontWeight: 400 | 500 | 600 | 700;
  letterSpacing: number;
  fontFamily?: string;
}

export const typography = {
  /** Display 40/48 SemiBold — hero/hero-metrics. */
  display: { fontSize: 40, lineHeight: 48, fontWeight: 600, letterSpacing: 0 },
  /** Title 28/36 SemiBold — page titles. */
  title: { fontSize: 28, lineHeight: 36, fontWeight: 600, letterSpacing: 0 },
  /** Heading 20/28 SemiBold — section headings. */
  heading: { fontSize: 20, lineHeight: 28, fontWeight: 600, letterSpacing: 0 },
  /** Body 16/24 Regular — the default reading size. */
  body: { fontSize: 16, lineHeight: 24, fontWeight: 400, letterSpacing: 0 },
  /** Strong 16/24 Medium — emphasized body, row titles. */
  strong: { fontSize: 16, lineHeight: 24, fontWeight: 500, letterSpacing: 0 },
  /** Label 14/20 Medium — control labels, buttons, nav items. */
  label: { fontSize: 14, lineHeight: 20, fontWeight: 500, letterSpacing: 0 },
  /** Small 12/18 Regular — helper/secondary text, badges. */
  small: { fontSize: 12, lineHeight: 18, fontWeight: 400, letterSpacing: 0 },
  /** Overline 11/16 SemiBold — section eyebrows, status labels. */
  overline: {
    fontSize: 11,
    lineHeight: 16,
    fontWeight: 600,
    letterSpacing: 0.11,
  },
  /** Money 32/40 SemiBold — primary monetary figures (tabular). */
  money: { fontSize: 32, lineHeight: 40, fontWeight: 600, letterSpacing: 0 },
  /** Mono 12/18 — technical/source identifiers (JetBrains Mono). */
  mono: {
    fontSize: 12,
    lineHeight: 18,
    fontWeight: 400,
    letterSpacing: 0,
    fontFamily: fontFamily.mono,
  },

  // ── Deprecated v1 aliases (map to the nearest v2 style; do not add new
  // consumers). Removed after apps/web + apps/mobile migrate. ──
  /** @deprecated use `heading` */
  headingSm: {
    fontSize: 14,
    lineHeight: 20,
    fontWeight: 500,
    letterSpacing: 0,
  },
  /** @deprecated use `strong` */
  bodyMedium: {
    fontSize: 16,
    lineHeight: 24,
    fontWeight: 500,
    letterSpacing: 0,
  },
  /** @deprecated use `label` */
  smallMedium: {
    fontSize: 14,
    lineHeight: 20,
    fontWeight: 500,
    letterSpacing: 0,
  },
  /** @deprecated use `overline` */
  caption: {
    fontSize: 11,
    lineHeight: 16,
    fontWeight: 600,
    letterSpacing: 0.11,
  },
} as const satisfies Record<string, TypeStyle>;

export type TypeToken = keyof typeof typography;
