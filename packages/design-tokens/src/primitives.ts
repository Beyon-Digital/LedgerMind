/**
 * Primitive color scales — verbatim from the Figma `LM / Primitives` variable
 * collection (file ow2pqKhjHANUgc2VLe4C7g, design_version 2.0.1). Semantic
 * tokens alias these; product UI must not consume primitives directly.
 */
export const primitives = {
  neutral: {
    0: "#ffffff",
    25: "#fbfbfc",
    50: "#f6f7f9",
    100: "#eff1f4",
    200: "#e6e9ee",
    300: "#d8dde5",
    400: "#a7afbc",
    500: "#7b8594",
    600: "#5e6878",
    700: "#424b5b",
    800: "#272e3a",
    900: "#171c25",
    950: "#0d1118",
  },
  violet: {
    50: "#f4f2ff",
    100: "#eae7ff",
    300: "#b9b1ff",
    500: "#6c63f0",
    600: "#5d54db",
    700: "#4e47b9",
  },
  blue: {
    50: "#eff6ff",
    300: "#94c6ff",
    500: "#3b82f6",
    700: "#2563b8",
  },
  green: {
    50: "#edf9f3",
    300: "#72d7a6",
    500: "#178f57",
    600: "#127a4a",
  },
  amber: {
    50: "#fff8e8",
    300: "#f5c76e",
    500: "#b76c00",
    600: "#945700",
  },
  red: {
    50: "#fff1f3",
    300: "#ff9eac",
    500: "#c83c4d",
    600: "#a92f40",
  },
} as const;

export type PrimitiveColor = keyof typeof primitives;
