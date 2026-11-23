import { darkPalette, lightPalette, type SpecPalette } from "./palette";

/**
 * Semantic color themes, built only from the shared specification's palette
 * (`palette.ts`, ADR-0012). The specification has one accent and two status
 * colours, so:
 *
 * - There are no tinted fills. `accentSubtle`, `positiveSubtle`,
 *   `dangerSubtle`, `surfaceSelected` and the `*Subtle` neutrals are the
 *   specification's `surface-2`; selected and active states pair it with the
 *   accent text and icon, never colour alone.
 * - Success and danger are the only status colours. `warning*` and `info*`
 *   stay as keys so existing components keep their tones, but they resolve to
 *   neutral text on `surface-2`: "needs review" and "held" are told apart by
 *   their words and icon (ADR-0012 item 5), not by a third colour.
 * - `accentStrong` is the specification's `accent-hover`, the darker (light)
 *   or lighter (dark) accent that keeps text on `surface-2` above 4.5:1.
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
  /** Text and icons on an accent or danger fill. */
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

function themeFrom(p: SpecPalette): SemanticColors {
  return {
    bgBase: p.bg,
    bgSubtle: p.surface2,
    surfacePrimary: p.surface,
    surfaceSecondary: p.surface2,
    surfaceElevated: p.surface,
    surfaceSelected: p.surface2,
    textPrimary: p.text,
    textSecondary: p.text2,
    textTertiary: p.text3,
    textInverse: p.accentFg,
    borderDefault: p.border,
    borderStrong: p.borderStrong,
    accentDefault: p.accent,
    accentStrong: p.accentHover,
    accentSubtle: p.surface2,
    infoDefault: p.text2,
    infoSubtle: p.surface2,
    positiveDefault: p.success,
    positiveSubtle: p.surface2,
    warningDefault: p.text,
    warningSubtle: p.surface2,
    dangerDefault: p.danger,
    dangerSubtle: p.surface2,
    actionDefault: p.accent,
    actionPressed: p.accentHover,
  };
}

export const lightColors: SemanticColors = themeFrom(lightPalette);
export const darkColors: SemanticColors = themeFrom(darkPalette);

export type ThemeName = "light" | "dark";
export const themes: Record<ThemeName, SemanticColors> = {
  light: lightColors,
  dark: darkColors,
};
