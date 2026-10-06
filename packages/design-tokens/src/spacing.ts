/**
 * Spacing scale — Figma `LM / Layout` spacing values, design_version 2.0.1.
 * Keys are the pixel values themselves (`spacing[16] === 16`); the v2.0.1
 * scale drops the legacy 2/6/10 half-steps.
 */
export const spacing = {
  0: 0,
  4: 4,
  8: 8,
  12: 12,
  16: 16,
  20: 20,
  24: 24,
  32: 32,
  40: 40,
  48: 48,
  64: 64,
} as const;

export type SpaceToken = keyof typeof spacing;
