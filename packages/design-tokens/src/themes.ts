import { primitives } from "./primitives";

/**
 * Semantic color themes — verbatim aliases from the Figma `LM / Color`
 * variable collection (Light / Dark modes), design_version 2.0.1.
 *
 * v2.0.1 changes vs the legacy palette: light-mode primary actions bind
 * `action/default` → violet/600 and `action/pressed` → violet/700 (stronger
 * fill semantics), `border/strong` → neutral/500 in BOTH modes, light
 * status defaults move to the 600/700 scale for contrast, and dark-mode
 * status defaults use the 300 scale.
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
  /** Primary action fill (48px controls, FABs, active nav affordances). */
  actionDefault: string;
  /** Primary action pressed fill. */
  actionPressed: string;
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
  textTertiary: neutral[600],
  textInverse: neutral[0],
  borderDefault: neutral[200],
  borderStrong: neutral[500],
  accentDefault: violet[500],
  accentStrong: violet[600],
  accentSubtle: violet[50],
  infoDefault: blue[700],
  infoSubtle: blue[50],
  positiveDefault: green[600],
  positiveSubtle: green[50],
  warningDefault: amber[600],
  warningSubtle: amber[50],
  dangerDefault: red[600],
  dangerSubtle: red[50],
  actionDefault: violet[600],
  actionPressed: violet[700],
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
  borderStrong: neutral[500],
  accentDefault: violet[300],
  accentStrong: violet[300],
  accentSubtle: neutral[800],
  infoDefault: blue[300],
  infoSubtle: neutral[800],
  positiveDefault: green[300],
  positiveSubtle: neutral[800],
  warningDefault: amber[300],
  warningSubtle: neutral[800],
  dangerDefault: red[300],
  dangerSubtle: neutral[800],
  actionDefault: violet[300],
  actionPressed: violet[300],
};

export type ThemeName = "light" | "dark";
export const themes: Record<ThemeName, SemanticColors> = {
  light: lightColors,
  dark: darkColors,
};
