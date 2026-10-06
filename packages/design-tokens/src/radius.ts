/** Corner radii — Figma `LM / Layout` radius values, design_version 2.0.1. */
export const radius = {
  /** 4 — chips, tight cells. */
  xs: 4,
  /** 8 — small surfaces, checkboxes. */
  sm: 8,
  /** 12 — controls (buttons, inputs). */
  md: 12,
  /** 16 — rows, cards, nav items. */
  lg: 16,
  /** 20 — large cards, sheets. */
  xl: 20,
  /** 24 — hero/marketing surfaces. */
  "2xl": 24,
  /** 999 — pills, badges, avatars. */
  full: 999,
} as const;

export type RadiusToken = keyof typeof radius;
