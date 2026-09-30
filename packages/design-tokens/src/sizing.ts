/** Component sizing — Figma `Sizing` collection (px heights). */
export const sizing = {
  controlSm: 32,
  controlMd: 36,
  controlLg: 40,
  controlXl: 44,
  sidebar: 248,
  topbar: 64,
} as const;

export type SizingToken = keyof typeof sizing;
