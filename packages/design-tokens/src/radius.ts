/**
 * Corner radii — Figma `LM / Layout` radius values, design_version 2.0.1.
 *
 * ADR-0013 (native geometry follows the specification): controls and cards are
 * `sm` (8) and large containers, modals and sheets are `md` (12), matching
 * `--radius` and `--radius-lg` in spec.css. The numeric values stay put because
 * `@finops/ui` already reads `sm` and `md`; native components use these roles
 * instead of hard-coded numbers.
 */
export const radius = {
  /** 24 — buttons and inputs: a pill at their usual height (ADR-0017). */
  control: 24,
  /** 24 — every card, panel and card-like row on native (ADR-0017). */
  card: 24,
  /** 4 — chips, tight cells. */
  xs: 4,
  /** 8 — controls (buttons, inputs, switches) and cards. */
  sm: 8,
  /** 12 — large containers, sheets, the composer. */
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
