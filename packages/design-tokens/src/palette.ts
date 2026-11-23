/**
 * The shared design specification's palette (/Users/jai/.agents/DESIGN.md,
 * ADR-0012): warm neutrals, one terracotta accent, and danger and success as
 * the only status colours. Values are the specification's, verbatim, and
 * `spec.css` carries the same ones for web; `palette` here is what native
 * reads. A test in apps/mobile compares the two so they cannot drift.
 *
 * Product UI does not consume this directly; it reads the semantic themes in
 * `themes.ts`, which are built only from these values.
 */
export interface SpecPalette {
  /** Page. */
  bg: string;
  /** Inputs, popovers, raised areas. */
  surface: string;
  /** Hover, user messages, skeletons. */
  surface2: string;
  border: string;
  borderStrong: string;
  text: string;
  text2: string;
  /** Placeholders, meta. */
  text3: string;
  accent: string;
  accentHover: string;
  /** Text and icons on an accent or danger fill. */
  accentFg: string;
  danger: string;
  success: string;
}

export const lightPalette: SpecPalette = {
  bg: "#faf9f7",
  surface: "#ffffff",
  surface2: "#f3f1ec",
  border: "#e6e3dc",
  borderStrong: "#cfcabf",
  text: "#1f1e1b",
  text2: "#5e5b54",
  text3: "#6b675f",
  accent: "#b0502d",
  accentHover: "#9a4526",
  accentFg: "#ffffff",
  danger: "#b3261e",
  success: "#2a7348",
};

export const darkPalette: SpecPalette = {
  bg: "#1a1917",
  surface: "#232220",
  surface2: "#2c2b28",
  border: "#3a3835",
  borderStrong: "#4a4844",
  text: "#f2f0eb",
  text2: "#b5b1a8",
  text3: "#9a968d",
  accent: "#de7e56",
  accentHover: "#e8926c",
  accentFg: "#1a1917",
  danger: "#f0877e",
  success: "#6bc48f",
};
