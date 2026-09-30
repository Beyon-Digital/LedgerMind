import { primitives } from "./primitives";

/**
 * Semantic color themes — verbatim aliases from the Figma `Color` variable
 * collection (Light / Dark modes). Keys are the Figma variable paths.
 */
export interface SemanticColors {
  bgBase: string;
  bgSubtle: string;
  surfacePrimary: string;
  surfaceSecondary: string;
  surfaceElevated: string;
  surfaceSelected: string;
  textPrimary: string;
  textSecondary: string;
  textTertiary: string;
  textInverse: string;
  borderDefault: string;
  borderStrong: string;
  accentDefault: string;
  accentStrong: string;
  accentSubtle: string;
  infoDefault: string;
  infoSubtle: string;
  positiveDefault: string;
  positiveSubtle: string;
  warningDefault: string;
  warningSubtle: string;
  dangerDefault: string;
  dangerSubtle: string;
}

const { neutral, violet, blue, green, amber, red } = primitives;

export const lightColors: SemanticColors = {
  bgBase: neutral[25],
  bgSubtle: neutral[50],
  surfacePrimary: neutral[0],
  surfaceSecondary: neutral[50],
  surfaceElevated: neutral[0],
  surfaceSelected: violet[50],
  textPrimary: neutral[900],
  textSecondary: neutral[600],
  textTertiary: neutral[500],
  textInverse: neutral[0],
  borderDefault: neutral[200],
  borderStrong: neutral[300],
  accentDefault: violet[500],
  accentStrong: violet[600],
  accentSubtle: violet[50],
  infoDefault: blue[500],
  infoSubtle: blue[50],
  positiveDefault: green[500],
  positiveSubtle: green[50],
  warningDefault: amber[500],
  warningSubtle: amber[50],
  dangerDefault: red[500],
  dangerSubtle: red[50],
};

export const darkColors: SemanticColors = {
  bgBase: neutral[950],
  bgSubtle: neutral[900],
  surfacePrimary: neutral[900],
  surfaceSecondary: neutral[800],
  surfaceElevated: neutral[800],
  surfaceSelected: neutral[800],
  textPrimary: neutral[0],
  textSecondary: neutral[300],
  textTertiary: neutral[400],
  textInverse: neutral[950],
  borderDefault: neutral[700],
  borderStrong: neutral[600],
  accentDefault: violet[300],
  accentStrong: violet[300],
  accentSubtle: neutral[800],
  infoDefault: blue[500],
  infoSubtle: neutral[800],
  positiveDefault: green[500],
  positiveSubtle: neutral[800],
  warningDefault: amber[500],
  warningSubtle: neutral[800],
  dangerDefault: red[500],
  dangerSubtle: neutral[800],
};

export type ThemeName = "light" | "dark";
export const themes: Record<ThemeName, SemanticColors> = {
  light: lightColors,
  dark: darkColors,
};
