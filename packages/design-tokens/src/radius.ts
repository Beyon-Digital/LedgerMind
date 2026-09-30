/** Corner radii — Figma `Radius` collection. */
export const radius = {
  none: 0,
  xs: 6,
  sm: 8,
  md: 10,
  lg: 12,
  xl: 14,
  "2xl": 18,
  "3xl": 24,
  full: 999,
} as const;

export type RadiusToken = keyof typeof radius;
