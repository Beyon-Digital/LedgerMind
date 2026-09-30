/**
 * Layout breakpoints. Design baselines: 390×844 mobile, 1440×1200 desktop.
 * Below `compact` the app uses drawer navigation; above it uses the sidebar.
 */
export const breakpoints = {
  /** <= compactMax renders the mobile/drawer shell. */
  compactMax: 767,
  tablet: 768,
  desktop: 1024,
  wide: 1440,
} as const;
