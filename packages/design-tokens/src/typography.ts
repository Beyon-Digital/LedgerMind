/**
 * Type scale extracted from the Figma specimen (`01 Foundations`, `10:2` cover).
 * Family is Inter everywhere; numerals use tabular figures for money.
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
}

export const typography = {
  /** 32/40 Bold — hero numbers (cover title). */
  display: { fontSize: 32, lineHeight: 40, fontWeight: 700, letterSpacing: 0 },
  /** 24/32 SemiBold — page titles, KPI values. */
  title: { fontSize: 24, lineHeight: 32, fontWeight: 600, letterSpacing: 0 },
  /** 18/26 SemiBold — section headings. */
  heading: { fontSize: 18, lineHeight: 26, fontWeight: 600, letterSpacing: 0 },
  /** 15/22 SemiBold — card titles, entity names. */
  headingSm: { fontSize: 15, lineHeight: 22, fontWeight: 600, letterSpacing: 0 },
  /** 14/20 Regular — body text. */
  body: { fontSize: 14, lineHeight: 20, fontWeight: 400, letterSpacing: 0 },
  /** 14/20 Medium — emphasized body. */
  bodyMedium: { fontSize: 14, lineHeight: 20, fontWeight: 500, letterSpacing: 0 },
  /** 12/18 Regular — dense body, table cells. */
  small: { fontSize: 12, lineHeight: 18, fontWeight: 400, letterSpacing: 0 },
  /** 12/18 Medium — labels, nav items, buttons. */
  smallMedium: { fontSize: 12, lineHeight: 18, fontWeight: 500, letterSpacing: 0 },
  /** 11/16 Medium +1% tracking — captions, badges, overlines. */
  caption: { fontSize: 11, lineHeight: 16, fontWeight: 500, letterSpacing: 0.11 },
} as const satisfies Record<string, TypeStyle>;

export type TypeToken = keyof typeof typography;
