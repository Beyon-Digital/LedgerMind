/**
 * Layout breakpoints — design-map `breakpoints`, design_version 2.0.1.
 * compact <768 (one column + 4 tabs), medium 768–1199 (88px rail + adaptive
 * split), wide ≥1200 (232px sidebar, list/detail or focus+evidence).
 */
export const breakpoints = {
  /** <= compactMax renders the compact/bottom-nav shell. */
  compactMax: 767,
  /** First medium (rail) width. */
  mediumMin: 768,
  /** Last medium width; >= wideMin renders the wide sidebar shell. */
  mediumMax: 1199,
  wideMin: 1200,
} as const;
